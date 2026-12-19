//! Connection profiles: which API, which identity provider and which OAuth client a command uses.
//!
//! The configuration file holds no secret. Credentials live in the OS credential store
//! (`cdl-auth`), keyed by the profile name.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::{CliError, Result};

/// The profile a command uses when neither `--profile` nor `CDL_PROFILE` selects one.
pub const DEFAULT_PROFILE: &str = "production";

/// The public OAuth client of the command line tool. It has no secret.
pub const DEFAULT_CLIENT_ID: &str = "cli";

const CONFIG_FILE_NAME: &str = "config.toml";

/// One target environment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    /// The gateway origin, for example `https://api.creative-downloads.com`.
    pub api_url: Url,
    /// The `OpenID` Connect issuer, for example `https://auth.creative-downloads.com/realms/CreativeDownloads`.
    pub issuer: Url,
    /// The OAuth client ID.
    #[serde(default = "default_client_id")]
    pub client_id: String,
    /// The web app origin. Commands use it to print links to the Studio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_url: Option<Url>,
}

fn default_client_id() -> String {
    DEFAULT_CLIENT_ID.to_owned()
}

/// The configuration file.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ConfigFile {
    /// The profile to use when the command line does not name one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_profile: Option<String>,
    /// Profiles that the user added or changed. Built-in profiles apply when a name is missing here.
    #[serde(default)]
    pub profiles: BTreeMap<String, Profile>,
}

/// The built-in profiles. A profile with the same name in the configuration file replaces one of these.
pub fn builtin_profiles() -> BTreeMap<String, Profile> {
    let mut profiles = BTreeMap::new();
    profiles.insert(
        DEFAULT_PROFILE.to_owned(),
        Profile {
            api_url: parse_static("https://api.creative-downloads.com"),
            issuer: parse_static("https://auth.creative-downloads.com/realms/CreativeDownloads"),
            client_id: DEFAULT_CLIENT_ID.to_owned(),
            web_url: Some(parse_static("https://creative-downloads.com")),
        },
    );
    profiles.insert(
        "local".to_owned(),
        Profile {
            api_url: parse_static("https://localhost:5050"),
            issuer: parse_static("http://localhost:8080/realms/CreativeDownloads"),
            client_id: DEFAULT_CLIENT_ID.to_owned(),
            web_url: Some(parse_static("https://localhost:7219")),
        },
    );
    profiles
}

fn parse_static(value: &str) -> Url {
    Url::parse(value).expect("built-in URLs are valid")
}

impl ConfigFile {
    /// Reads the configuration file. A missing file is an empty configuration.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|error| {
                CliError::Config(format!("cannot parse {}: {error}", path.display()))
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(CliError::Config(format!("cannot read {}: {error}", path.display()))),
        }
    }

    /// Writes the configuration file and creates its directory when necessary.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self).map_err(|error| {
            CliError::Config(format!("cannot write the configuration: {error}"))
        })?;
        std::fs::write(path, text)?;
        Ok(())
    }

    /// All profiles: the built-in ones, replaced or extended by the file.
    pub fn all_profiles(&self) -> BTreeMap<String, Profile> {
        let mut profiles = builtin_profiles();
        profiles.extend(self.profiles.clone());
        profiles
    }
}

/// Where the configuration and the records of interrupted publishes live.
#[derive(Debug, Clone)]
pub struct Paths {
    pub config_dir: PathBuf,
}

impl Paths {
    /// Resolves the platform configuration directory, or `CDL_CONFIG_DIR` when it is set.
    pub fn resolve() -> Result<Self> {
        if let Some(dir) = std::env::var_os("CDL_CONFIG_DIR") {
            return Ok(Self { config_dir: PathBuf::from(dir) });
        }
        let dirs = directories::ProjectDirs::from("com", "Creative Downloads", "cdl").ok_or_else(
            || CliError::Config("cannot find a home directory for the configuration".to_owned()),
        )?;
        Ok(Self { config_dir: dirs.config_dir().to_path_buf() })
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join(CONFIG_FILE_NAME)
    }
}

/// Values from the command line and the environment that override the selected profile.
#[derive(Debug, Default, Clone)]
pub struct ProfileOverrides {
    pub profile: Option<String>,
    pub api_url: Option<Url>,
    pub issuer: Option<Url>,
    pub client_id: Option<String>,
}

/// The profile that a command runs against, after all overrides.
#[derive(Debug, Clone)]
pub struct ResolvedProfile {
    pub name: String,
    pub profile: Profile,
}

/// Selects the profile and applies the overrides.
pub fn resolve_profile(file: &ConfigFile, overrides: &ProfileOverrides) -> Result<ResolvedProfile> {
    let name = overrides
        .profile
        .clone()
        .or_else(|| file.default_profile.clone())
        .unwrap_or_else(|| DEFAULT_PROFILE.to_owned());
    let profiles = file.all_profiles();
    let base = profiles.get(&name).cloned();
    let profile = match (base, &overrides.api_url, &overrides.issuer) {
        (Some(mut profile), api_url, issuer) => {
            if let Some(api_url) = api_url {
                profile.api_url = api_url.clone();
            }
            if let Some(issuer) = issuer {
                profile.issuer = issuer.clone();
            }
            profile
        }
        (None, Some(api_url), Some(issuer)) => Profile {
            api_url: api_url.clone(),
            issuer: issuer.clone(),
            client_id: DEFAULT_CLIENT_ID.to_owned(),
            web_url: None,
        },
        (None, _, _) => {
            return Err(CliError::Config(format!(
                "the profile '{name}' does not exist; add it with 'cdl config set {name} --api-url <url> --issuer <url>'"
            )));
        }
    };
    let profile =
        Profile { client_id: overrides.client_id.clone().unwrap_or(profile.client_id), ..profile };
    check_transport("API", &profile.api_url)?;
    check_transport("issuer", &profile.issuer)?;
    Ok(ResolvedProfile { name, profile })
}

/// Refuses an address that would send a token in clear text. Plain `http` is allowed only to the
/// own machine, for a local development stack.
pub fn check_transport(role: &str, url: &Url) -> Result<()> {
    let loopback = match url.host() {
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    };
    match url.scheme() {
        "https" => Ok(()),
        "http" if loopback => Ok(()),
        _ => Err(CliError::Config(format!(
            "the {role} address {url} must use https; plain http is allowed only to localhost"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_is_the_default_profile() {
        let resolved =
            resolve_profile(&ConfigFile::default(), &ProfileOverrides::default()).unwrap();
        assert_eq!(resolved.name, DEFAULT_PROFILE);
        assert_eq!(resolved.profile.client_id, DEFAULT_CLIENT_ID);
    }

    #[test]
    fn an_unknown_profile_needs_both_urls() {
        let overrides =
            ProfileOverrides { profile: Some("review".to_owned()), ..ProfileOverrides::default() };
        assert!(resolve_profile(&ConfigFile::default(), &overrides).is_err());
    }

    #[test]
    fn overrides_replace_profile_values() {
        let overrides = ProfileOverrides {
            profile: Some("local".to_owned()),
            api_url: Some(Url::parse("https://api.example.test").unwrap()),
            client_id: Some("other".to_owned()),
            ..ProfileOverrides::default()
        };
        let resolved = resolve_profile(&ConfigFile::default(), &overrides).unwrap();
        assert_eq!(resolved.profile.api_url.as_str(), "https://api.example.test/");
        assert_eq!(resolved.profile.client_id, "other");
    }

    #[test]
    fn plain_http_is_allowed_only_to_the_own_machine() {
        for allowed in [
            "https://api.example.test",
            "http://localhost:8080",
            "http://127.0.0.1:1",
            "http://[::1]:2",
        ] {
            assert!(check_transport("API", &Url::parse(allowed).unwrap()).is_ok(), "{allowed}");
        }
        for refused in ["http://api.example.test", "ftp://localhost"] {
            assert!(check_transport("API", &Url::parse(refused).unwrap()).is_err(), "{refused}");
        }
        let overrides = ProfileOverrides {
            issuer: Some(Url::parse("http://auth.example.test/realms/x").unwrap()),
            ..ProfileOverrides::default()
        };
        assert!(resolve_profile(&ConfigFile::default(), &overrides).is_err());
    }

    #[test]
    fn the_file_round_trips() {
        let mut file =
            ConfigFile { default_profile: Some("local".to_owned()), ..ConfigFile::default() };
        file.profiles.insert("review".to_owned(), builtin_profiles()["local"].clone());
        let text = toml::to_string_pretty(&file).unwrap();
        let parsed: ConfigFile = toml::from_str(&text).unwrap();
        assert_eq!(parsed.profiles["review"], file.profiles["review"]);
    }
}
