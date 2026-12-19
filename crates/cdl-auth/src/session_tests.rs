//! Token source precedence, caching, rotation and refresh-once behaviour against a wiremock
//! identity provider. No test touches the OS credential store or a real host.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;
use url::Url;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use cdl_core::{AccessTokenSource, CliError, Secret};

use super::{CredentialOrigin, EnvironmentCredentials, SignInTarget, TokenSession};
use crate::Reporter;
use crate::login::sign_out;
use crate::store::{CredentialStore, MemoryStore, StoredCredential};

const PROFILE: &str = "test";
const TOKEN_PATH: &str = "/realms/test/protocol/openid-connect/token";

#[derive(Debug, Default)]
struct RecordingReporter {
    warnings: Mutex<Vec<String>>,
}

impl Reporter for RecordingReporter {
    fn status(&self, _message: &str) {}
    fn warn(&self, message: &str) {
        self.warnings.lock().unwrap().push(message.to_owned());
    }
}

struct Fixture {
    server: MockServer,
    issuer: Url,
    store: Arc<MemoryStore>,
    reporter: Arc<RecordingReporter>,
}

impl Fixture {
    async fn start() -> Self {
        let server = MockServer::start().await;
        let issuer = Url::parse(&format!("{}/realms/test", server.uri())).unwrap();
        let base = issuer.as_str();
        Mock::given(method("GET"))
            .and(path("/realms/test/.well-known/openid-configuration"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "issuer": base,
                "authorization_endpoint": format!("{base}/protocol/openid-connect/auth"),
                "token_endpoint": format!("{base}/protocol/openid-connect/token"),
                "device_authorization_endpoint": format!("{base}/protocol/openid-connect/auth/device"),
                "revocation_endpoint": format!("{base}/protocol/openid-connect/revoke"),
                "jwks_uri": format!("{base}/protocol/openid-connect/certs"),
            })))
            .mount(&server)
            .await;
        Self {
            server,
            issuer,
            store: Arc::new(MemoryStore::default()),
            reporter: Arc::new(RecordingReporter::default()),
        }
    }

    fn store_sign_in(&self, refresh_token: &str) {
        let credential = StoredCredential::new(Secret::new(refresh_token), &self.issuer, "cli");
        self.store.save(PROFILE, &credential).unwrap();
    }

    fn stored_refresh_token(&self) -> Option<String> {
        self.store.load(PROFILE).unwrap().map(|c| c.refresh_token.expose().to_owned())
    }

    fn session(&self, environment: EnvironmentCredentials) -> TokenSession {
        let target = SignInTarget {
            profile: PROFILE.to_owned(),
            issuer: self.issuer.clone(),
            client_id: "cli".to_owned(),
        };
        let store: Arc<dyn CredentialStore> = Arc::clone(&self.store) as Arc<dyn CredentialStore>;
        let reporter: Arc<dyn Reporter> = Arc::clone(&self.reporter) as Arc<dyn Reporter>;
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        TokenSession::new(target, environment, store, http).with_reporter(reporter)
    }

    async fn token_calls(&self) -> usize {
        let requests = self.server.received_requests().await.unwrap_or_default();
        requests.iter().filter(|request| request.url.path() == TOKEN_PATH).count()
    }

    fn warnings(&self) -> Vec<String> {
        self.reporter.warnings.lock().unwrap().clone()
    }
}

fn refresh_with(refresh_token: &str) -> wiremock::MockBuilder {
    Mock::given(method("POST"))
        .and(path(TOKEN_PATH))
        .and(body_string_contains("grant_type=refresh_token"))
        .and(body_string_contains(format!("refresh_token={refresh_token}")))
}

fn issued(access_token: &str, refresh_token: &str, expires_in: u64) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "access_token": access_token,
        "token_type": "Bearer",
        "expires_in": expires_in,
        "refresh_token": refresh_token,
        "refresh_expires_in": 1800,
        "scope": "openid profile email",
        "not-before-policy": 0,
    }))
}

fn environment(access: Option<&str>, refresh: Option<&str>) -> EnvironmentCredentials {
    EnvironmentCredentials {
        access_token: access.map(Secret::new),
        refresh_token: refresh.map(Secret::new),
    }
}

#[tokio::test]
async fn an_access_token_variable_wins_and_is_never_refreshed() {
    let fixture = Fixture::start().await;
    fixture.store_sign_in("stored");
    let session = fixture.session(environment(Some("env-access"), Some("env-refresh")));

    assert_eq!(session.origin(), CredentialOrigin::AccessTokenVariable);
    assert_eq!(session.access_token().await.unwrap().expose(), "env-access");
    assert!(fixture.server.received_requests().await.unwrap_or_default().is_empty());
}

const FAKE_PAT: &str = "cdl_pat_FAKEfakeFAKEfakeFAKEfakeFAKEfakeFAKEfak";

#[tokio::test]
async fn a_personal_access_token_is_sent_as_is_and_shows_only_its_prefix() {
    let fixture = Fixture::start().await;
    fixture.store_sign_in("stored");
    let session = fixture.session(environment(Some(FAKE_PAT), None));

    assert_eq!(session.origin(), CredentialOrigin::AccessTokenVariable);
    assert_eq!(session.personal_access_token_prefix().as_deref(), Some("cdl_pat_FAKE"));
    let grant = session.access().await.unwrap();
    assert_eq!(grant.token.expose(), FAKE_PAT);
    assert_eq!(grant.expires_at, None);
    assert!(fixture.server.received_requests().await.unwrap_or_default().is_empty());
}

#[tokio::test]
async fn a_personal_access_token_in_the_refresh_variable_never_reaches_the_identity_provider() {
    let fixture = Fixture::start().await;
    let session = fixture.session(environment(None, Some(FAKE_PAT)));

    let error = session.access_token().await.unwrap_err();
    assert!(matches!(error, CliError::Input(_)), "{error:?}");
    assert!(error.to_string().contains("CDL_TOKEN"));
    assert!(!error.to_string().contains(FAKE_PAT));
    assert!(fixture.server.received_requests().await.unwrap_or_default().is_empty());
}

#[tokio::test]
async fn a_refresh_token_variable_wins_over_the_store_and_is_never_stored() {
    let fixture = Fixture::start().await;
    fixture.store_sign_in("stored");
    refresh_with("env-refresh")
        .respond_with(issued("a1", "env-refresh", 300))
        .expect(1)
        .mount(&fixture.server)
        .await;
    let session = fixture.session(environment(None, Some("env-refresh")));

    assert_eq!(session.origin(), CredentialOrigin::RefreshTokenVariable);
    assert_eq!(session.access_token().await.unwrap().expose(), "a1");
    assert_eq!(fixture.stored_refresh_token().as_deref(), Some("stored"));
}

#[tokio::test]
async fn the_stored_sign_in_is_used_and_a_rotated_token_replaces_it() {
    let fixture = Fixture::start().await;
    fixture.store_sign_in("rt-1");
    refresh_with("rt-1")
        .respond_with(issued("a1", "rt-2", 300))
        .expect(1)
        .mount(&fixture.server)
        .await;
    let session = fixture.session(EnvironmentCredentials::default());

    assert_eq!(session.origin(), CredentialOrigin::CredentialStore);
    assert_eq!(session.access_token().await.unwrap().expose(), "a1");
    assert_eq!(fixture.stored_refresh_token().as_deref(), Some("rt-2"));
    assert_eq!(session.refresh_token().await.unwrap().expose(), "rt-2");
    assert_eq!(fixture.warnings(), [] as [String; 0]);
}

#[tokio::test]
async fn concurrent_callers_share_one_refresh() {
    let fixture = Fixture::start().await;
    fixture.store_sign_in("rt-1");
    refresh_with("rt-1")
        .respond_with(issued("a1", "rt-1", 300).set_delay(Duration::from_millis(200)))
        .expect(1)
        .mount(&fixture.server)
        .await;
    let session = Arc::new(fixture.session(EnvironmentCredentials::default()));

    let callers: Vec<_> = (0..8)
        .map(|_| {
            let session = Arc::clone(&session);
            tokio::spawn(async move { session.access_token().await.unwrap() })
        })
        .collect();
    for caller in callers {
        assert_eq!(caller.await.unwrap().expose(), "a1");
    }
    assert_eq!(session.access_token().await.unwrap().expose(), "a1");
    assert_eq!(fixture.token_calls().await, 1);
}

#[tokio::test]
async fn a_token_that_expires_within_the_margin_is_refreshed_again() {
    let fixture = Fixture::start().await;
    fixture.store_sign_in("rt-1");
    refresh_with("rt-1")
        .respond_with(issued("a1", "rt-1", 20))
        .expect(2)
        .mount(&fixture.server)
        .await;
    let session = fixture.session(EnvironmentCredentials::default());

    session.access_token().await.unwrap();
    session.access_token().await.unwrap();
    assert_eq!(fixture.token_calls().await, 2);
}

#[tokio::test]
async fn a_rotated_refresh_token_variable_warns_once_and_stays_in_memory() {
    let fixture = Fixture::start().await;
    refresh_with("env-refresh")
        .respond_with(issued("a1", "rt-2", 20))
        .expect(1)
        .mount(&fixture.server)
        .await;
    refresh_with("rt-2")
        .respond_with(issued("a2", "rt-3", 20))
        .expect(1)
        .mount(&fixture.server)
        .await;
    let session = fixture.session(environment(None, Some("env-refresh")));

    assert_eq!(session.access_token().await.unwrap().expose(), "a1");
    assert_eq!(session.access_token().await.unwrap().expose(), "a2");
    assert_eq!(fixture.warnings().len(), 1, "{:?}", fixture.warnings());
    assert!(fixture.warnings()[0].contains("CDL_REFRESH_TOKEN"));
    assert_eq!(fixture.stored_refresh_token(), None);
}

#[tokio::test]
async fn a_missing_sign_in_asks_for_login() {
    let fixture = Fixture::start().await;
    let session = fixture.session(EnvironmentCredentials::default());

    let error = session.access_token().await.unwrap_err();
    assert!(matches!(error, CliError::Unauthenticated(_)), "{error:?}");
    assert!(error.to_string().contains("cdl auth login"));
}

#[tokio::test]
async fn a_sign_in_of_another_issuer_is_not_sent() {
    let fixture = Fixture::start().await;
    let other = Url::parse("https://auth.example.test/realms/Other").unwrap();
    fixture.store.save(PROFILE, &StoredCredential::new(Secret::new("rt"), &other, "cli")).unwrap();
    let session = fixture.session(EnvironmentCredentials::default());

    assert!(matches!(session.access_token().await, Err(CliError::Unauthenticated(_))));
    assert_eq!(fixture.token_calls().await, 0);
}

#[tokio::test]
async fn a_refused_refresh_token_asks_for_login() {
    let fixture = Fixture::start().await;
    fixture.store_sign_in("revoked");
    refresh_with("revoked")
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": "invalid_grant",
            "error_description": "Token is not active",
        })))
        .mount(&fixture.server)
        .await;
    let session = fixture.session(EnvironmentCredentials::default());

    let error = session.access_token().await.unwrap_err();
    assert!(matches!(error, CliError::Unauthenticated(_)), "{error:?}");
    assert!(error.to_string().contains("Token is not active"));
}

#[tokio::test]
async fn sign_out_deletes_the_entry_when_revocation_fails() {
    let fixture = Fixture::start().await;
    fixture.store_sign_in("rt-1");
    let session = fixture.session(EnvironmentCredentials::default());
    let reporter = RecordingReporter::default();

    // oauth2 refuses a revocation endpoint without TLS, as RFC 7009 demands; the loopback mock
    // is plain HTTP, so this exercises the warning path.
    let outcome = sign_out(&session, &reporter).await.unwrap();
    assert!(outcome.was_signed_in);
    assert!(!outcome.revoked);
    assert_eq!(reporter.warnings.lock().unwrap().len(), 1);
    assert_eq!(fixture.stored_refresh_token(), None);
}
