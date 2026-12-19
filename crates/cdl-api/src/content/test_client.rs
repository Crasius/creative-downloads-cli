//! An API client against a loopback wiremock server, with a fixed bearer token.

use std::sync::Arc;

use cdl_core::{AccessTokenSource, ApiClient, Result, Secret};
use url::Url;

struct FixedToken;

#[async_trait::async_trait]
impl AccessTokenSource for FixedToken {
    async fn access_token(&self) -> Result<Secret> {
        Ok(Secret::new("token"))
    }
}

pub fn client(base: &str) -> ApiClient {
    ApiClient::new(
        Url::parse(base).unwrap(),
        cdl_core::http::build_http_client().unwrap(),
        Arc::new(FixedToken),
    )
}
