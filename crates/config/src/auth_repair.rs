//! Explicit in-memory counterpart to @npmcli/config validate() and repair().
//! Never write a migrated credential or trust a project-provided destination.
use crate::{Config, Layer, RegistryCredentials, Source, nerf_dart};
use base64::engine::general_purpose::{GeneralPurpose, NO_PAD};
use base64::{Engine, alphabet};
use std::io;
use url::Url;

const KEYS: [&str; 9] = [
    "_authtoken",
    "-authtoken",
    "_auth",
    "_authToken",
    "username",
    "_password",
    "email",
    "certfile",
    "keyfile",
];

fn present(layer: &Layer, key: &str) -> bool {
    layer
        .get(key)
        .and_then(|v| v.last())
        .is_some_and(|v| !v.is_empty())
}
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "ERR_INVALID_AUTH: unscoped registry credentials require a trusted registry",
    )
}
impl Config {
    pub fn validate_auth(&self) -> io::Result<()> {
        for source in [Source::Global, Source::User, Source::Project] {
            if let Some(layer) = self.layers.get(&source)
                && KEYS.iter().any(|key| present(layer, key))
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    /// Return a repaired snapshot. Only migrate the user's own settings or
    /// global settings, and only to the exact HTTPS registry confirmed by the
    /// caller. Reject interpolated values rather than copying expanded secrets.
    pub fn repair_auth(&self, trusted_registry: &str) -> io::Result<Self> {
        if self.validate_auth().is_ok() {
            return Ok(self.clone());
        }
        let registry = Url::parse(trusted_registry).map_err(|_| invalid())?;
        if registry.scheme() != "https"
            || !registry.username().is_empty()
            || registry.password().is_some()
            || registry.fragment().is_some()
            || registry.query().is_some()
            || !registry.path().ends_with('/')
            || self.interpolated("registry")
            || !matches!(
                self.source("registry"),
                Some(Source::User | Source::Global | Source::Builtin | Source::Default)
            )
            || self
                .get("registry")
                .and_then(|s| Url::parse(s).ok())
                .as_ref()
                != Some(&registry)
        {
            return Err(invalid());
        }
        let scope = nerf_dart(registry.as_str()).map_err(|_| invalid())?;
        let mut out = self.clone();
        // A changed credential set must not reuse the original transport session.
        out.session = std::sync::Arc::new(());
        for source in [Source::User, Source::Global] {
            let Some(layer) = self.layers.get(&source) else {
                continue;
            };
            for key in KEYS {
                if !present(layer, key) {
                    continue;
                }
                if self.interpolated(key) {
                    return Err(invalid());
                }
                let pair = match key {
                    "username" => Some("_password"),
                    "_password" => Some("username"),
                    "certfile" => Some("keyfile"),
                    "keyfile" => Some("certfile"),
                    _ => None,
                };
                let dest = format!("{scope}:{key}");
                let remove = matches!(key, "_authtoken" | "-authtoken")
                    || pair.is_some_and(|name| {
                        !present(layer, name) || self.source(&format!("{scope}:{name}")).is_some()
                    })
                    || out.source(&dest).is_some();
                let target = out.layers.get_mut(&source).expect("cloned layer");
                if let Some(value) = target.remove(key)
                    && !remove
                {
                    target.insert(dest, value);
                }
            }
        }
        out.validate_auth()?;
        Ok(out)
    }
}

/// A local preview of npm's handling of unresolved user-level auth variables.
/// It cannot be used as a transport config or saved to an npmrc file.
pub struct PlaceholderRepair {
    settings: Config,
    registry: String,
    variable: Option<String>,
}

impl Config {
    /// Preview one unresolved user placeholder for a caller-confirmed HTTPS
    /// registry. The loader records only the name of a missing variable.
    /// Never expand it again or copy any credential layers into this view.
    pub fn preview_unresolved_auth(&self, registry: &str) -> io::Result<PlaceholderRepair> {
        let variable = self.unresolved_user_auth.as_deref().ok_or_else(invalid)?;
        let literal = format!("${{{variable}}}");
        let prefix = crate::basic_auth::scope(registry)?;
        let allowed = [
            Source::Cli,
            Source::User,
            Source::Global,
            Source::Builtin,
            Source::Default,
        ];
        let source = self.source("registry").ok_or_else(invalid)?;
        if self.source("_auth") != Some(Source::User)
            || self.get_all_at(Source::User, "_auth") != [literal]
            || self.get("registry") != Some(registry)
            || self.interpolated("registry")
            || !allowed.contains(&source)
            || KEYS
                .iter()
                .any(|key| self.source(&format!("{prefix}:{key}")).is_some())
        {
            return Err(invalid());
        }
        let mut without = self.clone();
        let user = without.layers.get_mut(&Source::User).ok_or_else(invalid)?;
        user.remove("_auth");
        without.validate_auth()?;
        Ok(PlaceholderRepair {
            settings: Config::default(),
            registry: registry.to_owned(),
            variable: Some(variable.to_owned()),
        })
    }
}

impl PlaceholderRepair {
    pub fn literal(&self, registry: &str) -> Option<String> {
        self.variable
            .as_ref()
            .filter(|_| self.registry == registry)
            .map(|variable| format!("${{{variable}}}"))
    }

    /// Match Buffer.from(..., 'base64') only for the known missing variable
    /// name. The $ and braces are outside the alphabet. Node tolerates a
    /// partial final quartet and replaces invalid UTF-8 in the display.
    pub fn credentials(&self, registry: &str) -> io::Result<RegistryCredentials> {
        if self.registry == registry
            && let Some(variable) = &self.variable
        {
            let mut text = variable.as_str();
            if text.len() % 4 == 1 {
                text = &text[..text.len() - 1];
            }
            let config = NO_PAD.with_decode_allow_trailing_bits(true);
            let decoder = GeneralPurpose::new(&alphabet::URL_SAFE, config);
            let bytes = decoder.decode(text).map_err(|_| invalid())?;
            let decoded = String::from_utf8_lossy(&bytes);
            let (username, password) = decoded.split_once(':').unwrap_or((&decoded, ""));
            return Ok(RegistryCredentials {
                username: Some(username.to_owned()),
                password: Some(password.to_owned()),
                ..Default::default()
            });
        }
        self.settings.user_credentials(registry)
    }

    pub fn clear(&mut self, registry: &str) -> io::Result<()> {
        self.settings.clear_user_credentials(registry)?;
        if self.registry == registry {
            self.variable = None;
        }
        Ok(())
    }

    pub fn set(&mut self, registry: &str, credentials: &RegistryCredentials) -> io::Result<()> {
        self.settings.set_user_credentials(registry, credentials)?;
        if self.registry == registry {
            self.variable = None;
        }
        Ok(())
    }
}
