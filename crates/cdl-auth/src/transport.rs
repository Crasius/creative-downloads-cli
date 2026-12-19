//! The HTTP transport of the `oauth2` crate, backed by the one `reqwest::Client` of the process.
//!
//! `oauth2` 5 ships an adapter only for reqwest 0.12, while the workspace uses reqwest 0.13. This
//! adapter converts the `http` request of `oauth2` to a reqwest request and the reqwest response
//! back, so token calls share the connection pool, TLS setup and user agent of the API calls.

use std::future::Future;
use std::pin::Pin;

use oauth2::{AsyncHttpClient, HttpRequest, HttpResponse};

/// A failed token endpoint call below the OAuth layer.
#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error(transparent)]
    Request(#[from] reqwest::Error),
    #[error("cannot build the HTTP response: {0}")]
    Response(#[from] http::Error),
}

/// The `oauth2` HTTP client over the workspace `reqwest::Client`.
#[derive(Debug, Clone)]
pub struct Transport {
    http: reqwest::Client,
}

impl Transport {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }

    /// The plain client, for calls outside the OAuth flows (the discovery document).
    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }
}

impl<'c> AsyncHttpClient<'c> for Transport {
    type Error = TransportError;
    type Future = Pin<Box<dyn Future<Output = Result<HttpResponse, TransportError>> + Send + 'c>>;

    fn call(&'c self, request: HttpRequest) -> Self::Future {
        Box::pin(async move {
            let request = reqwest::Request::try_from(request)?;
            let response = self.http.execute(request).await?;
            let mut builder =
                http::Response::builder().status(response.status()).version(response.version());
            for (name, value) in response.headers() {
                builder = builder.header(name, value);
            }
            let body = response.bytes().await?;
            Ok(builder.body(body.to_vec())?)
        })
    }
}
