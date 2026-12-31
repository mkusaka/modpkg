//! Error context from npm-registry-fetch's cache-only packument lookup.
use modpkg_arborist::Error;
use modpkg_config::Config;
use modpkg_npm_package_arg::{Kind, resolve};
use std::path::Path;

fn cache_miss_url(config: &Config, name: &str, spec: &str) -> Option<String> {
    let requested = resolve(Some(name), spec, Path::new(".")).ok()?;
    // The registry fetcher resolves npm aliases to their registry target.
    let package = if requested.kind == Kind::Alias {
        requested.sub_spec.as_deref()?
    } else {
        &requested
    };
    if package.registry != Some(true)
        || !matches!(package.kind, Kind::Version | Kind::Range | Kind::Tag)
    {
        return None;
    }
    let registry = config.registry_for(package.name.as_deref()?);
    // The common endpoint validator refuses credentials, query strings,
    // fragments, control characters and unsafe paths; never echo raw config.
    modpkg_npm_registry_fetch::endpoint(registry, package.escaped_name.as_deref()?)
        .ok()
        .map(Into::into)
}

fn cache_miss(config: &Config, name: &str, spec: &str, error: &str) -> Option<Error> {
    // Match the precise local miss; keep manifest errors and all online
    // failures on their established paths, even if their text contains a code.
    if config.offline()
        && error == "ENOTCACHED: registry metadata unavailable offline"
        && let Some(url) = cache_miss_url(config, name, spec)
    {
        return Some(Error::new(
            "ENOTCACHED",
            format!(
                "request to {url} failed: cache mode is 'only-if-cached' but no cached response is available."
            ),
        ));
    }
    None
}

pub(super) fn for_install(config: &Config, name: &str, spec: &str, error: String) -> Error {
    cache_miss(config, name, spec, &error).unwrap_or_else(|| Error::new("EFETCH", error))
}

pub(super) fn for_requested(config: &Config, name: &str, spec: &str, error: String) -> String {
    // Explicit package requests fetch before Arborist places dependencies;
    // other failures already carry their command-specific code and message.
    cache_miss(config, name, spec, &error).map_or(error, |err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offline_looking_online_error_still_uses_the_fetch_path() {
        let config = Config::default();
        assert!(!config.offline());
        let raw = "ENOTCACHED: registry metadata unavailable offline";
        let err = for_install(&config, "husky", "^9", raw.to_string());
        assert_eq!((err.code, err.message.as_str()), ("EFETCH", raw));
        assert_eq!(for_requested(&config, "husky", "^9", raw.into()), raw);
    }
}
