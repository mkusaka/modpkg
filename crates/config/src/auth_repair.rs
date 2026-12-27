//! Explicit in-memory counterpart to @npmcli/config validate() and repair().
//! Never write a migrated credential or trust a project-provided destination.
use crate::{Config, Layer, Source, nerf_dart};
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
