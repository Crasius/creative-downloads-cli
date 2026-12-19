//! The HTTP client of the Creative Downloads gateway.
//!
//! The gateway routes by the first path segment: `/content/v1/...` reaches the Content service,
//! `/creators/v1/...` the Creator service. Every request carries the bearer token of
//! [`AccessTokenSource`]. Idempotent methods (GET, PUT, DELETE) retry on transient failures
//! (connection errors, 408, 429, 5xx) with exponential backoff; POST and PATCH run once, because a
//! retried create could create twice. A POST that does the same work twice without harm opts in
//! with [`ApiRequest::idempotent`].

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{self, HeaderMap, HeaderValue};
use reqwest::{Method, StatusCode};
use reqwest_middleware::{ClientBuilder, ClientWithMiddleware};
use reqwest_retry::RetryTransientMiddleware;
use reqwest_retry::policies::ExponentialBackoff;
use serde::Serialize;
use serde::de::DeserializeOwned;
use url::Url;

use crate::error::{ApiFailure, CliError, Result};
use crate::secret::Secret;

const USER_AGENT: &str = concat!("cdl/", env!("CARGO_PKG_VERSION"));
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_RETRIES: u32 = 3;
const JSON_PATCH_CONTENT_TYPE: &str = "application/json-patch+json";

/// A backend service behind the gateway.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Content,
    Creators,
}

impl Service {
    fn prefix(self) -> [&'static str; 2] {
        match self {
            Self::Content => ["content", "v1"],
            Self::Creators => ["creators", "v1"],
        }
    }
}

/// Supplies the bearer token for API calls. `cdl-auth` implements it with the stored sign-in;
/// tests implement it with a fixed value.
#[async_trait::async_trait]
pub trait AccessTokenSource: Send + Sync {
    async fn access_token(&self) -> Result<Secret>;
}

/// Builds the one `reqwest::Client` of the process: rustls with the platform verifier, HTTP/2,
/// connection reuse across all calls.
///
/// A read that waits longer than [`READ_TIMEOUT`] fails, so a stalled gateway or identity
/// provider cannot hold a pipeline job until the CI timeout. The client follows no redirects: a
/// 307 or 308 from a token endpoint would send the refresh token to the new address.
pub fn build_http_client() -> Result<reqwest::Client> {
    let builder = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none());
    // Slim container images (`debian:*-slim`, `ubuntu`) have no CA store, and the platform
    // verifier refuses to start without one. On Linux the client therefore also trusts the Mozilla
    // roots that the binary carries. The system store still applies, so a company TLS proxy works.
    #[cfg(target_os = "linux")]
    let builder = builder.tls_certs_merge(
        webpki_root_certs::TLS_SERVER_ROOT_CERTS
            .iter()
            .map(|root| reqwest::Certificate::from_der(root))
            .collect::<reqwest::Result<Vec<_>>>()?,
    );
    builder.build().map_err(CliError::from)
}

/// The authenticated client of the gateway API.
#[derive(Clone)]
pub struct ApiClient {
    base: Url,
    raw: reqwest::Client,
    retrying: ClientWithMiddleware,
    single: ClientWithMiddleware,
    tokens: Arc<dyn AccessTokenSource>,
}

impl std::fmt::Debug for ApiClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ApiClient")
            .field("base", &self.base.as_str())
            .finish_non_exhaustive()
    }
}

/// A request body. JSON bodies are serialized when the request is built.
#[derive(Debug)]
enum Body {
    Json(Vec<u8>),
    JsonPatch(Vec<u8>),
    Multipart(reqwest::multipart::Form),
}

/// One API request; build it with [`ApiClient::request`] and finish it with a `send_*` method.
#[derive(Debug)]
#[must_use = "a request does nothing until it is sent"]
pub struct ApiRequest<'a> {
    client: &'a ApiClient,
    method: Method,
    url: Url,
    body: Option<Body>,
    if_match: Option<String>,
    idempotent: bool,
}

/// A successful response with its headers, for calls that need `Location` or `ETag`.
#[derive(Debug)]
pub struct ApiResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: bytes::Bytes,
}

impl ApiClient {
    pub fn new(base: Url, raw: reqwest::Client, tokens: Arc<dyn AccessTokenSource>) -> Self {
        let policy = ExponentialBackoff::builder().build_with_max_retries(MAX_RETRIES);
        let retrying = ClientBuilder::new(raw.clone())
            .with(RetryTransientMiddleware::new_with_policy(policy))
            .build();
        let single = ClientBuilder::new(raw.clone()).build();
        Self { base, raw, retrying, single, tokens }
    }

    /// The plain client without the bearer token, for presigned upload and download addresses.
    pub fn raw_http(&self) -> &reqwest::Client {
        &self.raw
    }

    /// The gateway origin.
    pub fn base_url(&self) -> &Url {
        &self.base
    }

    /// A request to `segments` below the service prefix. Each segment is percent-encoded, so an
    /// ID or a slug can never change the path.
    pub fn request<S: AsRef<str>>(
        &self,
        method: Method,
        service: Service,
        segments: &[S],
    ) -> ApiRequest<'_> {
        let mut url = self.base.clone();
        if let Ok(mut path) = url.path_segments_mut() {
            path.pop_if_empty().extend(service.prefix()).extend(segments.iter().map(AsRef::as_ref));
        }
        let idempotent = matches!(method, Method::GET | Method::PUT | Method::DELETE);
        ApiRequest { client: self, method, url, body: None, if_match: None, idempotent }
    }

    pub fn get<S: AsRef<str>>(&self, service: Service, segments: &[S]) -> ApiRequest<'_> {
        self.request(Method::GET, service, segments)
    }

    pub fn post<S: AsRef<str>>(&self, service: Service, segments: &[S]) -> ApiRequest<'_> {
        self.request(Method::POST, service, segments)
    }

    pub fn put<S: AsRef<str>>(&self, service: Service, segments: &[S]) -> ApiRequest<'_> {
        self.request(Method::PUT, service, segments)
    }

    pub fn patch<S: AsRef<str>>(&self, service: Service, segments: &[S]) -> ApiRequest<'_> {
        self.request(Method::PATCH, service, segments)
    }

    pub fn delete<S: AsRef<str>>(&self, service: Service, segments: &[S]) -> ApiRequest<'_> {
        self.request(Method::DELETE, service, segments)
    }
}

impl ApiRequest<'_> {
    /// Adds one query pair.
    pub fn query(mut self, key: &str, value: impl AsRef<str>) -> Self {
        self.url.query_pairs_mut().append_pair(key, value.as_ref());
        self
    }

    /// Adds one query pair when the value is present.
    pub fn query_opt(self, key: &str, value: Option<impl AsRef<str>>) -> Self {
        match value {
            Some(value) => self.query(key, value),
            None => self,
        }
    }

    /// A JSON body.
    pub fn json<T: Serialize + ?Sized>(mut self, body: &T) -> Result<Self> {
        self.body = Some(Body::Json(serde_json::to_vec(body)?));
        Ok(self)
    }

    /// An RFC 6902 JSON Patch body.
    pub fn json_patch(mut self, patch: &json_patch::Patch) -> Result<Self> {
        self.body = Some(Body::JsonPatch(serde_json::to_vec(patch)?));
        Ok(self)
    }

    /// A `multipart/form-data` body, for example an image upload. Send it with POST: a form
    /// streams once, so it is never retried.
    pub fn multipart(mut self, form: reqwest::multipart::Form) -> Self {
        self.body = Some(Body::Multipart(form));
        self
    }

    /// Retries the request on transient failures like a GET. Only for a call that does the same
    /// work twice without harm, for example a confirmation or a cancel.
    pub fn idempotent(mut self) -> Self {
        self.idempotent = true;
        self
    }

    /// Optimistic concurrency: the server refuses the write with 409 or 412 when the row moved on.
    pub fn if_match(mut self, version: impl Into<String>) -> Self {
        self.if_match = Some(version.into());
        self
    }

    /// Sends the request and reads a JSON response.
    pub async fn send_json<T: DeserializeOwned>(self) -> Result<T> {
        let response = self.send().await?;
        serde_json::from_slice(&response.body)
            .map_err(|error| CliError::Protocol(format!("cannot read the response body: {error}")))
    }

    /// Sends the request and ignores a successful body.
    pub async fn send_empty(self) -> Result<()> {
        self.send().await.map(drop)
    }

    /// Sends the request; any 2xx status is a success.
    pub async fn send(self) -> Result<ApiResponse> {
        let token = self.client.tokens.access_token().await?;
        let client = if self.idempotent { &self.client.retrying } else { &self.client.single };
        let mut builder = client
            .request(self.method.clone(), self.url.clone())
            .bearer_auth(token.expose())
            .header(header::ACCEPT, HeaderValue::from_static("application/json"));
        if let Some(version) = &self.if_match {
            builder = builder.header(header::IF_MATCH, version.as_str());
        }
        builder = match self.body {
            Some(Body::Json(bytes)) => {
                builder.header(header::CONTENT_TYPE, "application/json").body(bytes)
            }
            Some(Body::JsonPatch(bytes)) => {
                builder.header(header::CONTENT_TYPE, JSON_PATCH_CONTENT_TYPE).body(bytes)
            }
            Some(Body::Multipart(form)) => builder.multipart(form),
            None => builder,
        };
        let response = builder.send().await?;
        let status = response.status();
        let headers = response.headers().clone();
        let body = response.bytes().await?;
        if status.is_success() {
            return Ok(ApiResponse { status, headers, body });
        }
        Err(CliError::Api(Box::new(failure_from(&self.method, &self.url, status, &body))))
    }
}

/// Reduces an error response to an [`ApiFailure`]. The services answer with RFC 7807 problems;
/// some endpoints answer `{ "error": ... }`, `{ "message": ... }`, a JSON string or plain text.
pub fn failure_from(method: &Method, url: &Url, status: StatusCode, body: &[u8]) -> ApiFailure {
    let problem: Option<serde_json::Value> = serde_json::from_slice(body).ok();
    let text = |key: &str| {
        problem
            .as_ref()
            .and_then(|value| value.get(key))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let mut detail = text("detail")
        .or_else(|| text("message"))
        .or_else(|| text("error"))
        .or_else(|| text("title"))
        .or_else(|| problem.as_ref().and_then(serde_json::Value::as_str).map(str::to_owned))
        .unwrap_or_else(|| String::from_utf8_lossy(body).chars().take(500).collect());
    if let Some(errors) = problem
        .as_ref()
        .and_then(|value| value.get("errors"))
        .and_then(serde_json::Value::as_object)
    {
        for (field, messages) in errors {
            let joined = messages
                .as_array()
                .map(|items| {
                    items.iter().filter_map(serde_json::Value::as_str).collect::<Vec<_>>().join(" ")
                })
                .unwrap_or_default();
            detail.push_str("; ");
            detail.push_str(field);
            detail.push_str(": ");
            detail.push_str(&joined);
        }
    }
    let extensions: serde_json::Map<String, serde_json::Value> = problem
        .and_then(|value| match value {
            serde_json::Value::Object(members) => Some(members),
            _ => None,
        })
        .map(|members| {
            members
                .into_iter()
                .filter(|(key, _)| !PROBLEM_MEMBERS.contains(&key.as_str()))
                .collect()
        })
        .unwrap_or_default();
    ApiFailure {
        status: status.as_u16(),
        method: method.to_string(),
        path: url.path().to_owned(),
        detail: detail.trim().to_owned(),
        reason: reason_of(&extensions),
        extensions,
    }
}

/// The refusal reason among the problem extensions: a string member named `reason`, or one whose
/// name ends in `Reason` (for example `planLimitReason`).
fn reason_of(extensions: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    let named = |key: &str| key == "reason" || key.ends_with("Reason");
    extensions
        .iter()
        .filter(|(key, _)| named(key))
        .find_map(|(_, value)| value.as_str())
        .map(str::to_owned)
}

/// The members RFC 7807 defines, plus the `errors` and `traceId` members that a problem of the
/// services may carry; everything else is an extension.
const PROBLEM_MEMBERS: [&str; 7] =
    ["type", "title", "status", "detail", "instance", "errors", "traceId"];

#[cfg(test)]
mod tests {
    use super::*;

    struct FixedToken;

    #[async_trait::async_trait]
    impl AccessTokenSource for FixedToken {
        async fn access_token(&self) -> Result<Secret> {
            Ok(Secret::new("token"))
        }
    }

    fn client(base: &str) -> ApiClient {
        ApiClient::new(
            Url::parse(base).unwrap(),
            build_http_client().unwrap(),
            Arc::new(FixedToken),
        )
    }

    #[test]
    fn segments_are_encoded_below_the_service_prefix() {
        let client = client("https://api.example.test");
        let request = client.get(Service::Creators, &["creators", "a b/c"]).query("x", "1");
        assert_eq!(
            request.url.as_str(),
            "https://api.example.test/creators/v1/creators/a%20b%2Fc?x=1"
        );
    }

    #[test]
    fn reads_problem_details_with_validation_errors_and_reason() {
        let body = br#"{"title":"Bad","detail":"The plan is invalid.","errors":{"path":["Too long."]},"packagePlanFailureReason":"invalid-path"}"#;
        let url = Url::parse("https://api.example.test/content/v1/x").unwrap();
        let failure = failure_from(&Method::POST, &url, StatusCode::BAD_REQUEST, body);
        assert_eq!(failure.detail, "The plan is invalid.; path: Too long.");
        assert_eq!(failure.reason.as_deref(), Some("invalid-path"));
        assert_eq!(failure.extension_str("packagePlanFailureReason"), Some("invalid-path"));
        assert!(failure.extension_str("detail").is_none());
    }

    #[test]
    fn falls_back_to_plain_text() {
        let url = Url::parse("https://api.example.test/content/v1/x").unwrap();
        let failure = failure_from(&Method::GET, &url, StatusCode::BAD_GATEWAY, b"upstream down");
        assert_eq!(failure.detail, "upstream down");
    }

    #[test]
    fn reads_a_json_string_body_without_its_quotes() {
        let url = Url::parse("https://api.example.test/content/v1/x").unwrap();
        let body = br#""A variant can require at most 20 tiers""#;
        let failure = failure_from(&Method::PUT, &url, StatusCode::BAD_REQUEST, body);
        assert_eq!(failure.detail, "A variant can require at most 20 tiers");
        assert!(failure.reason.is_none());
    }

    #[tokio::test]
    async fn sends_the_bearer_and_maps_errors() {
        use wiremock::matchers::{header, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/content/v1/creations/1"))
            .and(header("authorization", "Bearer token"))
            .respond_with(ResponseTemplate::new(404).set_body_string(r#"{"title":"Not Found"}"#))
            .mount(&server)
            .await;
        let error = client(&server.uri())
            .get(Service::Content, &["creations", "1"])
            .send_empty()
            .await
            .unwrap_err();
        assert_eq!(error.exit_code(), 5);
    }
}
