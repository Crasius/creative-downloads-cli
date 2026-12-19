//! The device flow against a wiremock identity provider that requires PKCE, as the real one does for
//! the `cli` client.

use serde_json::json;
use url::Url;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::{Provider, TokenLifetime};

const DEVICE_PATH: &str = "/realms/test/protocol/openid-connect/auth/device";
const TOKEN_PATH: &str = "/realms/test/protocol/openid-connect/token";

async fn provider(server: &MockServer) -> Provider {
    let issuer = Url::parse(&format!("{}/realms/test", server.uri())).unwrap();
    let base = issuer.as_str();
    Mock::given(method("GET"))
        .and(path("/realms/test/.well-known/openid-configuration"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "issuer": base,
            "authorization_endpoint": format!("{base}/protocol/openid-connect/auth"),
            "token_endpoint": format!("{base}/protocol/openid-connect/token"),
            "device_authorization_endpoint": format!("{base}/protocol/openid-connect/auth/device"),
        })))
        .mount(server)
        .await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    Provider::discover(http, &issuer, "cli").await.unwrap()
}

#[tokio::test]
async fn the_device_flow_sends_a_pkce_challenge_and_its_verifier() {
    let server = MockServer::start().await;
    let provider = provider(&server).await;
    Mock::given(method("POST"))
        .and(path(DEVICE_PATH))
        .and(body_string_contains("code_challenge_method=S256"))
        .and(body_string_contains("code_challenge="))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "device_code": "device-1",
            "user_code": "ABCD-EFGH",
            "verification_uri": "https://auth.example.test/device",
            "expires_in": 600,
            "interval": 1,
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(TOKEN_PATH))
        .and(body_string_contains("device_code=device-1"))
        .and(body_string_contains("code_verifier="))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "a1",
            "token_type": "Bearer",
            "expires_in": 300,
            "refresh_token": "r1",
        })))
        .expect(1)
        .mount(&server)
        .await;

    let authorization = provider.start_device_authorization(TokenLifetime::Session).await.unwrap();
    let tokens = provider.finish_device_authorization(&authorization).await.unwrap();

    assert_eq!(authorization.user_code(), "ABCD-EFGH");
    assert_eq!(tokens.access_token.expose(), "a1");
    let requests = server.received_requests().await.unwrap();
    let body = |request_path: &str| {
        let request = requests.iter().find(|r| r.url.path() == request_path).unwrap();
        String::from_utf8(request.body.clone()).unwrap()
    };
    let challenge = form_value(&body(DEVICE_PATH), "code_challenge");
    let verifier = form_value(&body(TOKEN_PATH), "code_verifier");
    assert_eq!(challenge, s256(&verifier));
}

fn form_value(body: &str, name: &str) -> String {
    url::form_urlencoded::parse(body.as_bytes())
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
        .unwrap()
}

fn s256(verifier: &str) -> String {
    let verifier = oauth2::PkceCodeVerifier::new(verifier.to_owned());
    oauth2::PkceCodeChallenge::from_code_verifier_sha256(&verifier).as_str().to_owned()
}
