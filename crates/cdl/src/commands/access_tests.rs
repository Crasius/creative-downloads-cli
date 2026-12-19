//! The access commands end to end: `creation create --access`, `access set` and `access tiers
//! clear` run against a loopback gateway. The tests read the requests that reached it and the
//! refusal that the command returns, with its next step and its exit code.

use clap::Parser as _;
use serde_json::json;
use uuid::Uuid;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use cdl_core::{ApiFailure, CliError, Result};

use super::media_tests::calls;
use crate::cli::{Cli, Command};
use crate::context::Context;

const CREATION: Uuid = Uuid::from_u128(1);
const DEFAULT_VARIANT: Uuid = Uuid::from_u128(2);
const CREATE: &str = "POST /content/v1/creations";

async fn run(server: &MockServer, arguments: &[&str]) -> Result<()> {
    let cli = Cli::try_parse_from(std::iter::once("cdl").chain(arguments.iter().copied()))
        .unwrap_or_else(|error| panic!("{error}"));
    let context = Context::for_gateway(&server.uri());
    match cli.command {
        Command::Creation(command) => super::creation::run(command, &context).await,
        Command::Access(command) => super::access::run(command, &context).await,
        other => panic!("not an access command: {other:?}"),
    }
}

/// The problem that both access routes send for a `members` variant without a tier.
fn members_refusal() -> ResponseTemplate {
    ResponseTemplate::new(400).set_body_raw(
        json!({
            "title": "A members-only variant needs a tier",
            "status": 400,
            "detail": "Choose a tier of a connected membership source before the variant \
                       becomes members-only.",
            "variantAccessFailureReason": "members-need-tier"
        })
        .to_string(),
        "application/problem+json",
    )
}

fn refusal(error: CliError) -> (u8, ApiFailure) {
    let code = error.exit_code();
    match error {
        CliError::Api(failure) => (code, *failure),
        other => panic!("expected an API refusal, got {other}"),
    }
}

/// Accepts only the create request of `--access public`. The 201 answer gives the default variant
/// the level `answered`.
async fn mount_public_create(server: &MockServer, answered: &str) {
    let created = json!({
        "creation": {
            "id": CREATION, "publicDisplayName": "Forest Pack", "form": "page", "kind": "other",
            "coverTone": "moss", "defaultVariantAccess": answered, "isViewableByVisitors": false,
            "createdAt": "2026-11-07T10:00:00Z", "lastChangedAt": "2026-11-07T10:00:00Z"
        },
        "defaultVariantId": DEFAULT_VARIANT
    });
    Mock::given(method("POST"))
        .and(path("/content/v1/creations"))
        .and(body_json(json!({
            "publicDisplayName": "Forest Pack", "form": "page", "defaultVariantAccess": "public"
        })))
        .respond_with(ResponseTemplate::new(201).set_body_json(created))
        .mount(server)
        .await;
}

#[tokio::test]
async fn create_sends_the_level_of_the_default_variant_in_the_create_request() {
    let server = MockServer::start().await;
    mount_public_create(&server, "public").await;

    run(&server, &["creation", "create", "Forest Pack", "--access", "public"]).await.unwrap();

    assert_eq!(calls(&server).await, [CREATE]);
}

#[tokio::test]
async fn create_fails_when_the_server_does_not_apply_the_level() {
    let server = MockServer::start().await;
    mount_public_create(&server, "private").await;

    let error = run(&server, &["creation", "create", "Forest Pack", "--access", "public"])
        .await
        .unwrap_err();

    assert_eq!(error.exit_code(), 1);
    let message = error.to_string();
    assert!(message.contains(&format!("'cdl access set {DEFAULT_VARIANT} public'")), "{message}");
    assert_eq!(calls(&server).await, [CREATE]);
}

#[tokio::test]
async fn create_refuses_members_before_any_request() {
    let server = MockServer::start().await;

    let error = run(&server, &["creation", "create", "Forest Pack", "--access", "members"])
        .await
        .unwrap_err();

    assert_eq!(error.exit_code(), 2);
    assert_eq!(calls(&server).await, Vec::<String>::new());
}

#[tokio::test]
async fn access_set_adds_the_tier_step_to_the_members_refusal() {
    let server = MockServer::start().await;
    let variant = Uuid::from_u128(3);
    Mock::given(method("PUT"))
        .and(path(format!("/content/v1/variants/{variant}/access")))
        .and(body_json(json!({ "downloadAccess": "members" })))
        .respond_with(members_refusal())
        .mount(&server)
        .await;

    let error =
        run(&server, &["access", "set", &variant.to_string(), "members"]).await.unwrap_err();

    let (code, failure) = refusal(error);
    assert_eq!(code, 7);
    assert!(failure.detail.starts_with("Choose a tier"), "{}", failure.detail);
    assert!(failure.detail.contains(&format!("'cdl access tiers set {variant} --tier ")));
}

#[tokio::test]
async fn access_set_names_the_variant_list_for_an_id_that_is_not_a_variant() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path(format!("/content/v1/variants/{CREATION}/access")))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    let error =
        run(&server, &["access", "set", &CREATION.to_string(), "public"]).await.unwrap_err();

    let (code, failure) = refusal(error);
    assert_eq!(code, 5);
    assert!(failure.detail.contains("'cdl variant list <creation-id>'"), "{}", failure.detail);
}

#[tokio::test]
async fn tiers_clear_adds_the_level_step_to_the_members_refusal() {
    let server = MockServer::start().await;
    let variant = Uuid::from_u128(3);
    Mock::given(method("PUT"))
        .and(path(format!("/content/v1/variants/{variant}/access-tiers")))
        .and(body_json(json!([])))
        .respond_with(members_refusal())
        .mount(&server)
        .await;

    let error =
        run(&server, &["access", "tiers", "clear", &variant.to_string()]).await.unwrap_err();

    let (code, failure) = refusal(error);
    assert_eq!(code, 7);
    assert!(failure.detail.starts_with("Choose a tier"), "{}", failure.detail);
    assert!(failure.detail.contains(&format!("'cdl access set {variant} <level>'")));
}
