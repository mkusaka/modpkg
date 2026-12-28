//! Explicit CLI registry selection for a single scoped package.
use modpkg_config::{Config, Source};
use modpkg_npm_registry_fetch::{get_auth, publication_identity};
use serde_json::Value;
use url::{Position, Url};

pub(super) fn check_name(scope: &str, manifest: &Value) -> Result<(), String> {
    if !manifest["name"]
        .as_str()
        .and_then(|name| name.split_once('/'))
        .is_some_and(|(owner, _)| owner == scope)
    {
        return Err("EREGISTRY: package does not match the explicit registry scope".into());
    }
    Ok(())
}

pub(super) fn authorize(
    scope: &str,
    raw: &str,
    config: &Config,
    base: &Url,
    target: &Url,
    stage: bool,
) -> Result<(), String> {
    let key = format!("{scope}:registry");
    if config.source(&key) != Some(Source::Cli)
        || config.interpolated(&key)
        || config.get(&key) != Some(raw)
        || base.scheme() != "https"
        || raw.trim_end_matches('/') != base.as_str().trim_end_matches('/')
    {
        return Err("EREGISTRY: expected explicit scoped HTTPS registry".into());
    }

    // A host-wide token must not opt a separate path into publishing. Also
    // check the read and write routes for narrower, conflicting credentials.
    let denied = "ENEEDAUTH: exact user registry credentials required";
    let prefix = &base[Position::BeforeHost..Position::AfterPath];
    let trusted = |field: &str| {
        let field = format!("//{prefix}:{field}");
        config.source(&field) == Some(Source::User)
            && !config.interpolated(&field)
            && config.get(&field).is_some_and(|v| !v.is_empty())
    };
    let auth = get_auth(base.as_str(), config).map_err(|_| denied)?;
    if auth.is_some() {
        for field in ["_authToken", "_auth", "username", "_password"] {
            let name = format!("//{prefix}:{field}");
            if config.get(&name).is_some_and(|s| !s.is_empty()) && !trusted(field) {
                return Err(denied.into());
            }
        }
        if !(trusted("_authToken")
            || trusted("_auth")
            || trusted("username") && trusted("_password"))
        {
            return Err(denied.into());
        }
    } else if !publication_identity(target, config, stage).map_err(|_| denied)? {
        return Err(denied.into());
    }

    let package = target.path().rsplit('/').next().ok_or(denied)?;
    let lookup = modpkg_npm_registry_fetch::endpoint(base.as_str(), package)?;
    for route in [&lookup, target] {
        if get_auth(route.as_str(), config).map_err(|_| denied)? != auth {
            return Err(denied.into());
        }
    }
    Ok(())
}
