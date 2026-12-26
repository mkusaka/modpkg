//! npm/cli lib/commands/{deprecate,undeprecate}.js.
use modpkg_config::{Config, Source};
use modpkg_node_semver::{Options, Range, SemVer};
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_npm_registry_fetch::{public_metadata, put_json, validate_remote_url};
use serde_json::Value;
use std::path::Path;
use url::Url;

pub(super) fn check_registry(cfg: &Config, url: &Url) -> Result<(), String> {
    validate_remote_url(url.as_str()).map_err(|e| e.to_string())?;
    if cfg.source("registry") != Some(Source::Cli) {
        return Err("EREGISTRY: specify --registry before changing package metadata".into());
    }
    let configured = super::ping::endpoint(cfg.get("registry").ok_or("invalid registry")?, "")?;
    if configured.origin() != url.origin() || !url.path().starts_with(configured.path()) {
        return Err("EREGISTRY: package registry differs from the explicit registry".into());
    }
    if public_metadata(url.as_str(), cfg).map_err(|e| e.to_string())?
        && !matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
    {
        return Err("ENEEDAUTH: This command requires you to be logged in.".into());
    }
    Ok(())
}

pub fn deprecate(command: &str, args: &[String]) -> Result<(), String> {
    let (cfg, args) = super::config::parse_options(args)?;
    let (pkg, message) = match (command, args.as_slice()) {
        ("deprecate", [pkg, message]) => (pkg, message.as_str()),
        ("undeprecate", [pkg]) => (pkg, ""),
        _ => {
            return Err(
                "EUSAGE: mod deprecate <package-spec> <message> | undeprecate <package-spec>"
                    .into(),
            );
        }
    };
    let spec = npa(pkg, Path::new(".")).map_err(|e| e.to_string())?;
    if !matches!(spec.kind, Kind::Range | Kind::Version) {
        return Err("invalid version range".into());
    }
    let name = spec.name.as_deref().ok_or("missing package name")?;
    let escaped = spec.escaped_name.as_deref().ok_or("missing package name")?;
    let range = Range::parse_with(
        spec.fetch_spec.as_deref().unwrap_or("*"),
        Options {
            include_prerelease: true,
            loose: false,
        },
    )
    .map_err(|_| "invalid version range")?;
    let mut url = super::ping::endpoint(cfg.registry_for(name), escaped)?;
    let dry_run = cfg.get("dry-run") == Some("true");
    if !dry_run {
        check_registry(&cfg, &url)?;
    }
    url.set_query(Some("write=true"));
    let mut pack = super::access::read(&cfg, &url)?;
    if pack["name"] != name {
        return Err("EMANIFESTMISMATCH: unexpected package name".into());
    }
    let versions = pack["versions"]
        .as_object_mut()
        .ok_or("invalid registry versions")?;
    let mut matched = vec![];
    for (version, manifest) in versions {
        if SemVer::parse(version).is_ok_and(|v| range.test(&v)) {
            if !manifest.is_object() {
                return Err("invalid registry manifest".into());
            }
            manifest["deprecated"] = Value::String(message.into());
            matched.push(version.clone());
        }
    }
    if matched.is_empty() {
        eprintln!(
            "mod warn deprecate No version found for {}",
            spec.raw_spec.escape_default()
        );
        return Ok(());
    }
    if !dry_run {
        url.set_query(None);
        let bytes = serde_json::to_vec(&pack).map_err(|e| e.to_string())?;
        put_json(url.as_str(), &cfg, &bytes).map_err(|e| e.to_string())?;
    }
    for version in matched {
        if message.is_empty() {
            eprintln!("mod notice undeprecating {name}@{version}");
        } else {
            eprintln!("mod notice deprecating {name}@{version} with message {message:?}");
        }
    }
    Ok(())
}
