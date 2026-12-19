//! What every command receives: the resolved profile, the output, the shared HTTP client and,
//! on first use, the authenticated API client.

use std::sync::{Arc, OnceLock};

use cdl_core::config::{ConfigFile, Paths, ProfileOverrides, ResolvedProfile, resolve_profile};
use cdl_core::{ApiClient, Result};

use crate::cli::GlobalArgs;
use crate::output::Output;

#[derive(Debug)]
pub struct Context {
    pub output: Output,
    pub paths: Paths,
    pub config: ConfigFile,
    pub profile: ResolvedProfile,
    pub http: reqwest::Client,
    /// False when the tool must never ask a question or open a browser (`--no-input`, `CI`).
    pub interactive: bool,
    api: OnceLock<ApiClient>,
}

impl Context {
    pub fn new(global: &GlobalArgs) -> Result<Self> {
        let paths = Paths::resolve()?;
        let config = ConfigFile::load(&paths.config_file())?;
        let overrides = ProfileOverrides {
            profile: global.profile.clone(),
            api_url: global.api_url.clone(),
            issuer: global.issuer.clone(),
            client_id: global.client_id.clone(),
        };
        let profile = resolve_profile(&config, &overrides)?;
        let running_in_ci = std::env::var("CI").is_ok_and(|value| {
            !value.is_empty() && !value.eq_ignore_ascii_case("false") && value != "0"
        });
        Ok(Self {
            output: Output::new(global.output, global.quiet),
            paths,
            config,
            profile,
            http: cdl_core::http::build_http_client()?,
            interactive: !global.no_input && !running_in_ci,
            api: OnceLock::new(),
        })
    }

    /// A context for command tests against a loopback gateway at `uri`: a fixed bearer token, JSON
    /// output, no status lines, never interactive.
    #[cfg(test)]
    pub fn for_gateway(uri: &str) -> Self {
        let http = cdl_core::http::build_http_client().expect("an HTTP client");
        let api = ApiClient::new(
            url::Url::parse(uri).expect("a gateway address"),
            http.clone(),
            Arc::new(FixedToken),
        );
        let overrides = ProfileOverrides {
            api_url: Some(api.base_url().clone()),
            ..ProfileOverrides::default()
        };
        let config = ConfigFile::default();
        let profile = resolve_profile(&config, &overrides).expect("the built-in default profile");
        Self {
            output: Output::new(crate::output::Format::Json, true),
            paths: Paths { config_dir: std::env::temp_dir() },
            config,
            profile,
            http,
            interactive: false,
            api: OnceLock::from(api),
        }
    }

    /// The API client, authenticated with the stored sign-in of the profile (or `CDL_TOKEN`,
    /// `CDL_REFRESH_TOKEN`).
    pub fn api(&self) -> &ApiClient {
        self.api.get_or_init(|| {
            let tokens = cdl_auth::token_source(&self.profile, self.http.clone())
                .with_reporter(Arc::new(self.output));
            ApiClient::new(
                self.profile.profile.api_url.clone(),
                self.http.clone(),
                Arc::new(tokens),
            )
        })
    }
}

/// The bearer token of command tests. The loopback gateway takes any token.
#[cfg(test)]
struct FixedToken;

// Written out instead of `#[async_trait]`, which this crate does not depend on.
#[cfg(test)]
impl cdl_core::AccessTokenSource for FixedToken {
    fn access_token<'life, 'future>(
        &'life self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<cdl_core::Secret>> + Send + 'future>,
    >
    where
        'life: 'future,
        Self: 'future,
    {
        Box::pin(async { Ok(cdl_core::Secret::new("token")) })
    }
}
