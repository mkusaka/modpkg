//! Revision-based registry changes from npm/cli workspaces/libnpmpublish/lib/unpublish.js.
use modpkg_config::{Config, Source};
use modpkg_node_semver::{Options, SemVer};
use modpkg_npm_package_arg::{Kind, PackageSpec};
use modpkg_npm_registry_fetch::{
    delete, endpoint, get_with_config, public_metadata, put_json, validate_remote_url,
};
use serde_json::Value;
use url::Url;

fn read(target: &Url, cfg: &Config) -> Result<Option<Value>, String> {
    let mut url = target.clone();
    url.query_pairs_mut().append_pair("write", "true");
    let bytes = match get_with_config(url.as_str(), cfg) {
        Ok(bytes) => bytes,
        Err(error)
            if error
                .get_ref()
                .and_then(|e| e.downcast_ref::<modpkg_npm_registry_fetch::errors::HttpError>())
                .is_some_and(|e| e.status.as_u16() == 404) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error.to_string()),
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| "EJSONPARSE: invalid registry response".into())
}

fn revision<'a>(doc: &'a Value, name: &str) -> Result<&'a str, String> {
    if doc["name"] != name || doc.get("_id").is_some_and(|id| id != name) {
        return Err("EMANIFESTMISMATCH: registry returned a different package".into());
    }
    doc["_rev"]
        .as_str()
        .filter(|r| {
            !r.is_empty()
                && r.len() <= 128
                && r.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
        .ok_or_else(|| "Invalid package revision".into())
}

// Never allow a packument to choose an arbitrary DELETE endpoint. Scoped
// packages may have either a scoped or a basename-only attachment filename.
pub(super) fn tarball(
    registry: &str,
    name: &str,
    version: &str,
    data: &Value,
) -> Result<Url, String> {
    let err = "EREGISTRY: unexpected tarball URL";
    if data.get("name").is_some_and(|n| n != name)
        || data.get("version").is_some_and(|v| v != version)
    {
        return Err("EMANIFESTMISMATCH: unexpected registry version".into());
    }
    let raw = data["dist"]["tarball"].as_str().ok_or(err)?;
    let short = name.rsplit('/').next().ok_or(err)?;
    for file in [name, short] {
        let expected = endpoint(registry, &format!("{name}/-/{file}-{version}.tgz"))?;
        // Match npm's legacy HTTP metadata but retain the configured
        // transport and authority for the actual request.
        if raw == expected.as_str()
            || (expected.scheme() == "https"
                && raw.strip_prefix("http://") == expected.as_str().strip_prefix("https://"))
        {
            return Ok(expected);
        }
    }
    Err(err.into())
}

fn remove_version(doc: &mut Value, version: &str) -> Result<(), String> {
    let obj = doc.as_object_mut().ok_or("Invalid packument")?;
    obj.shift_remove("_revisions");
    obj.shift_remove("_attachments");
    let versions = obj
        .get_mut("versions")
        .and_then(Value::as_object_mut)
        .ok_or("Invalid versions")?;
    versions.shift_remove(version);
    let options = Options {
        loose: true,
        ..Default::default()
    };
    let mut latest = None;
    for key in versions.keys() {
        let v = SemVer::parse_with(key, options).map_err(|_| "Invalid registry version")?;
        if latest.as_ref().is_none_or(|(prev, _)| &v >= prev) {
            latest = Some((v, key.clone()));
        }
    }
    let tags = obj
        .get_mut("dist-tags")
        .and_then(Value::as_object_mut)
        .ok_or("Invalid dist-tags")?;
    let replace = tags.get("latest").is_some_and(|v| v == version);
    tags.retain(|_, v| v.as_str() != Some(version));
    if replace {
        tags.insert(
            "latest".into(),
            latest.ok_or("No remaining versions")?.1.into(),
        );
    }
    Ok(())
}

fn check_destination(target: &Url, registry: &str, cfg: &Config) -> Result<(), String> {
    if (cfg.source("registry") != Some(Source::Cli) && super::user_registry(cfg) != Some(registry))
        || cfg.get("registry") != Some(registry)
        || cfg.interpolated("registry")
    {
        return Err("EREGISTRY: unpublish requires an explicit --registry".into());
    }
    validate_remote_url(registry).map_err(|_| "EREGISTRY: unsafe registry URL")?;
    if cfg.source("registry") == Some(Source::User) {
        let base =
            Url::parse(&format!("{}/", registry.trim_end_matches('/'))).map_err(|_| "EREGISTRY")?;
        super::scoped::authorize_routes(cfg, &base, target, false)?;
    }
    if public_metadata(target.as_str(), cfg)
        .map_err(|_| "ENEEDAUTH: invalid registry credentials")?
        && !matches!(target.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
    {
        return Err("ENEEDAUTH: scoped credentials required for unpublishing".into());
    }
    Ok(())
}

/// A workspace operation authorizes exactly one version and registry revision.
/// Check the entire selection before any writes, then reject changed revisions.
pub struct WorkspaceUnpublish<'a> {
    spec: &'a PackageSpec,
    registry: &'a str,
    cfg: &'a Config,
    rev: String,
}

impl<'a> WorkspaceUnpublish<'a> {
    pub fn prepare(
        spec: &'a PackageSpec,
        registry: &'a str,
        cfg: &'a Config,
        force: bool,
    ) -> Result<Self, String> {
        if !force || spec.kind != Kind::Version || SemVer::parse(&spec.raw_spec).is_err() {
            return Err("EUSAGE: workspace unpublish requires --force and exact versions".into());
        }
        let name = spec.name.as_deref().ok_or("Missing package name")?;
        let target = endpoint(
            registry,
            spec.escaped_name.as_deref().ok_or("Invalid package name")?,
        )?;
        check_destination(&target, registry, cfg)?;
        let mut doc = read(&target, cfg)?.ok_or("E404: missing workspace package")?;
        let rev = revision(&doc, name)?.to_owned();
        let version = &spec.raw_spec;
        let entry = doc["versions"]
            .get(version)
            .filter(|v| v.is_object())
            .ok_or_else(|| format!("E404: {name}@{version} is not published"))?;
        if entry.get("name").is_some_and(|v| v != name)
            || entry.get("version").is_some_and(|v| v != version)
        {
            return Err("EMANIFESTMISMATCH: unexpected registry version".into());
        }
        if doc["versions"].as_object().is_some_and(|v| v.len() > 1) {
            tarball(registry, name, version, entry)?;
            remove_version(&mut doc, version)?;
        }
        Ok(Self {
            spec,
            registry,
            cfg,
            rev,
        })
    }

    pub fn execute(self) -> Result<usize, String> {
        unpublish_inner(
            self.spec,
            self.registry,
            self.cfg,
            true,
            false,
            Selection::Workspace(&self.rev),
        )
    }
}

/// Return the initial version count for npm's success message.
pub fn unpublish(
    spec: &PackageSpec,
    registry: &str,
    cfg: &Config,
    force: bool,
    dry: bool,
) -> Result<usize, String> {
    unpublish_inner(spec, registry, cfg, force, dry, Selection::Normal)
}

/// Explicit library-only cleanup for npm packuments that have no versions.
/// Although the caller supplies an exact spec, this deletes the entire
/// document. The CLI and workspace operations never opt into this mode.
/// Refuse a nonempty or malformed versions field, even when forced.
pub fn unpublish_versionless(
    spec: &PackageSpec,
    registry: &str,
    cfg: &Config,
    force: bool,
    dry: bool,
) -> Result<usize, String> {
    if !force || spec.kind != Kind::Version || SemVer::parse(&spec.raw_spec).is_err() {
        return Err("EUSAGE: versionless cleanup requires force and an exact version".into());
    }
    unpublish_inner(spec, registry, cfg, force, dry, Selection::Versionless)
}

/// The npm command checks version counts before delegating to libnpmpublish.
/// The library then reloads the packument before mutating the registry.
/// Keep the direct library API single-read, and fail closed if the second
/// command read no longer describes the package the user selected.
pub fn unpublish_command(
    spec: &PackageSpec,
    registry: &str,
    cfg: &Config,
    force: bool,
    dry: bool,
) -> Result<usize, String> {
    unpublish_inner(spec, registry, cfg, force, dry, Selection::Command)
}

enum Selection<'a> {
    Normal,
    Command,
    Workspace(&'a str),
    Versionless,
}

fn unpublish_inner(
    spec: &PackageSpec,
    registry: &str,
    cfg: &Config,
    force: bool,
    dry: bool,
    selection: Selection<'_>,
) -> Result<usize, String> {
    let name = spec.name.as_deref().ok_or("Missing package name")?;
    let version = spec.raw_spec.as_str();
    let all = version == "*";
    if all && !force {
        return Err(
            "EUSAGE: Refusing to delete entire project. Run with --force to do this.".into(),
        );
    }
    if !all && (spec.kind != Kind::Version || SemVer::parse(version).is_err()) {
        return Err("EUSAGE: expected an exact version".into());
    }
    let target = endpoint(
        registry,
        spec.escaped_name.as_deref().ok_or("Invalid package name")?,
    )?;
    if !dry {
        check_destination(&target, registry, cfg)?;
    }
    let Some(mut doc) = read(&target, cfg)? else {
        if matches!(selection, Selection::Workspace(_)) {
            return Err("E404: workspace package disappeared after validation".into());
        }
        // An absent document has no revision to delete.
        return Ok(0);
    };
    if let Selection::Workspace(expected) = selection
        && (revision(&doc, name)? != expected
            || !doc["versions"].get(version).is_some_and(Value::is_object))
    {
        return Err(format!(
            "ECONFLICT: {name} changed after workspace validation"
        ));
    }
    let versions = doc["versions"].as_object();
    let count = versions.map_or(0, |v| v.len());
    if matches!(selection, Selection::Versionless) {
        if doc.get("versions").is_some() && versions.is_none_or(|v| !v.is_empty()) {
            return Err("EUSAGE: expected a package without versions".into());
        }
        revision(&doc, name)?;
    } else if !all {
        if count == 0 {
            return Err(format!(
                "EUSAGE: Refusing to delete {name}@{version}: the registry returned no versions for {name}."
            ));
        }
        if !versions.is_some_and(|v| v.contains_key(version)) {
            return Ok(count);
        }
        if count == 1 && !force {
            return Err("EUSAGE: Refusing to delete the last version of the package. It will block from republishing a new version for 24 hours. Run with --force to do this.".into());
        }
    }
    if dry {
        return Ok(count);
    }
    let rev = revision(&doc, name)?.to_owned();
    let change = endpoint(target.as_str(), &format!("-rev/{rev}"))?;
    let whole = all || count == 1 || matches!(selection, Selection::Versionless);
    let attachment = (!whole)
        .then(|| tarball(registry, name, version, &doc["versions"][version]))
        .transpose()?;
    if matches!(selection, Selection::Command) && read(&target, cfg)?.as_ref() != Some(&doc) {
        return Err(format!(
            "ECONFLICT: {name} changed after unpublish validation"
        ));
    }
    if let Some(attachment) = attachment {
        remove_version(&mut doc, version)?;
        let bytes = serde_json::to_vec(&doc).map_err(|_| "Invalid registry metadata")?;
        put_json(change.as_str(), cfg, &bytes).map_err(|e| e.to_string())?;
        // A concurrent republish must never lose its attachment.
        let cleanup = || -> Result<(), String> {
            let updated = read(&target, cfg)?.ok_or("Unconfirmed registry revision")?;
            let next = revision(&updated, name)?;
            if rev == next
                || !updated["versions"]
                    .as_object()
                    .is_some_and(|versions| !versions.contains_key(version))
            {
                return Err("Unconfirmed registry revision".into());
            }
            let url = endpoint(attachment.as_str(), &format!("-rev/{next}"))?;
            delete(url.as_str(), cfg).map_err(|e| e.to_string())?;
            Ok(())
        };
        cleanup()
            .map_err(|e| format!("Package metadata updated, tarball deletion incomplete: {e}"))?;
    } else {
        delete(change.as_str(), cfg).map_err(|e| e.to_string())?;
    }
    Ok(count)
}
