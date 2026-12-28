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

    authorize_routes(config, base, target, stage)
}

/// A registry and credential explicitly paired in the user's npmrc may be
/// used for a single package. Neither project settings nor a manifest can
/// select an additional destination. Never infer a signing or OIDC target.
pub fn user_registry(config: &Config) -> Option<&str> {
    let raw = config.get("registry")?;
    if config.source("registry") != Some(Source::User)
        || config.interpolated("registry")
        || config.offline()
        || config.source("cafile") == Some(Source::Project)
        || config.get("strict-ssl") == Some("false")
    {
        return None;
    }
    let base = Url::parse(&format!("{}/", raw.trim_end_matches('/'))).ok()?;
    if base.scheme() != "https"
        || base.cannot_be_a_base()
        || !base.username().is_empty()
        || base.password().is_some()
        || base.query().is_some()
        || base.fragment().is_some()
        || base.as_str().trim_end_matches('/') != raw.trim_end_matches('/')
        || get_auth(base.as_str(), config).ok()?.is_none()
    {
        return None;
    }
    authorize_routes(config, &base, &base, false).ok()?;
    Some(raw)
}

pub(super) fn authorize_routes(
    config: &Config,
    base: &Url,
    target: &Url,
    stage: bool,
) -> Result<(), String> {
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
