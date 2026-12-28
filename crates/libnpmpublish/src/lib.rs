//! Directory and tarball publishing and local preflight, adapted from npm/cli workspaces/libnpmpublish
//! and lib/commands/publish.js.
mod identity;
mod scoped;
pub use identity::{PackageIdentity, publish_with_identity};
pub use scoped::user_registry;
pub mod provenance;
mod unpublish;
use base64::{Engine, engine::general_purpose::STANDARD};
use modpkg_config::Config;
use modpkg_libnpmpack::{Archive, Options as PackOptions, Package};
use modpkg_node_semver::{SemVer, valid_range};
use modpkg_npm_package_arg::{Kind, resolve};
use modpkg_npm_registry_fetch::{public_metadata, publish_json, validate_remote_url};
use modpkg_package_json::PackageJson;
use modpkg_run_script::{RunOptions, run_script_pkg};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
pub use unpublish::{WorkspaceUnpublish, unpublish, unpublish_command, unpublish_versionless};
use url::Url;

#[derive(Default)]
pub struct Options {
    pub script_notice: Option<fn(&str)>,
    pub stage: bool,
    /// Restrict an explicit --@scope:registry to a single scoped directory.
    pub registry_scope: Option<String>,
    pub provenance: bool,
    #[cfg(feature = "sigstore-tuf")]
    pub signing: Option<provenance::Signing>,
    #[cfg(feature = "sigstore-tuf")]
    pub supplied_provenance: Option<provenance::Supplied>,
    pub provenance_file: Option<PathBuf>,
    pub npm_version: Option<String>,
    pub node_version: Option<String>,
    pub default_tag: Option<String>,
    pub default_access: Option<String>,
    pub tag: Option<String>,
    pub access: Option<String>,
    pub ignore_scripts: bool,
    pub script_shell: Option<PathBuf>,
    pub foreground: bool,
    pub force: bool,
    pub workspace_prefix: Option<PathBuf>,
    pub global_ignore_file: Option<PathBuf>,
}

impl Options {
    pub fn signs(&self) -> bool {
        #[cfg(feature = "sigstore-tuf")]
        if self.signing.is_some() {
            return self.provenance
                && self.provenance_file.is_none()
                && self.supplied_provenance.is_none()
                && !self.force
                && !self.stage
                && self.registry_scope.is_none()
                && self.workspace_prefix.is_none()
                && self.access.as_deref() == Some("public");
        }
        false
    }

    pub fn verifies_file(&self) -> bool {
        #[cfg(feature = "sigstore-tuf")]
        if let (Some(bundle), Some(path)) = (&self.supplied_provenance, &self.provenance_file) {
            return bundle.matches(path);
        }
        false
    }

    fn command(&self) -> &'static str {
        if self.stage { "stage" } else { "publish" }
    }
}

pub struct Report {
    pub transparency_log_url: Option<String>,
    pub changes: Vec<String>,
    pub tag: String,
    pub access: String,
    pub contents: Value,
    pub publish_registry: Option<String>,
    pub config_warnings: Vec<String>,
}

fn publish_config(manifest: &Value) -> (Option<String>, Vec<String>) {
    let config = &manifest["publishConfig"];
    let mut diagnostics = modpkg_config::Diagnostics::default();
    if let Some(settings) = config.as_object() {
        for key in settings
            .keys()
            .filter(|s| s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        {
            diagnostics.check_unknown(modpkg_config::Origin::PublishConfig, key);
        }
    }
    // Only credential-free HTTP(S) destinations may be used for preview notices.
    let registry = config["registry"]
        .as_str()
        .filter(|s| validate_remote_url(s).is_ok())
        .map(str::to_owned);
    (registry, diagnostics.take_warnings())
}

fn check_manifest(root: &Path, opts: &Options) -> Result<(Value, String, String), String> {
    if root.join("package.json").is_symlink() {
        return Err("Refusing symlinked package.json".into());
    }
    let manifest = PackageJson::load(root)?.content;
    let (tag, access) = settings(root, &manifest, opts)?;
    Ok((manifest, tag, access))
}

fn settings(root: &Path, manifest: &Value, opts: &Options) -> Result<(String, String), String> {
    if manifest["private"] == true {
        return Err("EPRIVATE: This package has been marked as private".into());
    }
    if manifest.get("packageExtensions").is_some() {
        return Err("EPACKAGEEXTENSIONS: packageExtensions is only honored at the project root and must not be published.".into());
    }
    let config = &manifest["publishConfig"];
    let explicit = opts
        .tag
        .as_deref()
        .or_else(|| config["tag"].as_str())
        .or(opts.default_tag.as_deref());
    let tag = explicit.unwrap_or("latest");
    let access = opts
        .access
        .as_deref()
        .or_else(|| config["access"].as_str())
        .or(opts.default_access.as_deref())
        .unwrap_or("default");
    let access = if access == "private" {
        "restricted"
    } else {
        access
    };
    let name = manifest["name"].as_str().ok_or("Missing package name")?;
    if valid_range(tag).is_some() {
        return Err(format!("Tag name must not be a valid SemVer range: {tag}"));
    }
    let spec = resolve(Some(name), tag, root).map_err(|e| e.to_string())?;
    if spec.kind != Kind::Tag {
        return Err("EINVALIDTAGNAME: invalid tag".into());
    }
    if !matches!(access, "public" | "restricted" | "default") {
        return Err("EUSAGE: invalid access level".into());
    }
    if access == "restricted" && spec.scope.is_none() {
        return Err("EUNSCOPED: Can't restrict access to unscoped packages.".into());
    }
    let version = SemVer::parse(
        manifest["version"]
            .as_str()
            .ok_or("Missing package version")?,
    )
    .map_err(|_| "EBADSEMVER: invalid package version".to_owned())?;
    if !opts.force && !version.prerelease.is_empty() && explicit.is_none() {
        return Err(
            "You must specify a tag using --tag when publishing a prerelease version.".into(),
        );
    }
    Ok((tag.to_owned(), access.to_owned()))
}

fn lifecycle(
    root: &Path,
    pkg: &Value,
    event: &str,
    opts: &Options,
    dry: bool,
) -> Result<(), String> {
    if opts.ignore_scripts {
        return Ok(());
    }
    let mut run = RunOptions::new(root, event);
    run.inherit = opts.foreground;
    run.script_shell = opts.script_shell.clone();
    run.env.insert("npm_config_dry_run".into(), dry.to_string());
    run.env.insert("npm_command".into(), opts.command().into());
    let out = run_script_pkg(&run, pkg).map_err(|e| e.to_string())?;
    if out.code != 0 {
        return Err(format!("{event} failed with code {}", out.code));
    }
    Ok(())
}

/// Validate all selected workspace destinations before the first hook or upload.
/// A private member remains excluded even if an earlier hook changes it.
pub fn preflight_workspace(
    root: &Path,
    name: &str,
    opts: &Options,
    registry: (&str, &Config),
) -> Result<bool, String> {
    check_workspace(root, name, opts, registry, false)
}

/// Validate the whole workspace selection before the first exchange.
/// Each package must still authorize its own upload in publish_with_identity.
pub fn preflight_workspace_for_exchange(
    root: &Path,
    name: &str,
    opts: &Options,
    registry: (&str, &Config),
) -> Result<bool, String> {
    check_workspace(root, name, opts, registry, true)
}

fn check_workspace(
    root: &Path,
    name: &str,
    opts: &Options,
    registry: (&str, &Config),
    exchange: bool,
) -> Result<bool, String> {
    if root.canonicalize().map_err(|e| e.to_string())? != root || !root.is_dir() {
        return Err("Refusing changed workspace path".into());
    }
    let (manifest, _, _) = match check_manifest(root, opts) {
        Err(e) if e.starts_with("EPRIVATE:") => return Ok(false),
        other => other?,
    };
    if manifest["name"] != name {
        return Err("EMANIFESTMISMATCH: workspace name changed".into());
    }
    if exchange {
        let (base, _) = destination(registry.0, registry.1, &manifest, opts)?;
        if base.scheme() != "https" {
            return Err("EREGISTRY: identity exchange requires HTTPS".into());
        }
    } else {
        endpoint(registry.0, registry.1, &manifest, opts)?;
    }
    Ok(true)
}

pub fn publish(
    root: &Path,
    opts: &Options,
    workspaces: &[PathBuf],
    registry: Option<(&str, &Config)>,
) -> Result<Report, String> {
    if opts.provenance && !opts.signs() {
        if opts.provenance_file.is_some() {
            return Err("EUSAGE: provenance and provenance-file cannot be used together".into());
        }
        return Err(provenance::automatic_error(|key| {
            std::env::var_os(key).is_some_and(|value| !value.is_empty())
        }));
    }
    if let Some(path) = &opts.provenance_file
        && (!opts.verifies_file() || registry.is_none())
    {
        let (_, subject) = provenance::read_bundle(path)?;
        // Build a local candidate without running any publish hooks or contacting the registry.
        let preview = Options {
            ignore_scripts: true,
            global_ignore_file: opts.global_ignore_file.clone(),
            workspace_prefix: opts.workspace_prefix.clone(),
            tag: opts.tag.clone(),
            access: opts.access.clone(),
            ..Default::default()
        };
        let package = publish_package(root, &preview, workspaces, None, None)?;
        provenance::check_subject(&subject, &package.contents)?;
        return Err("ENOTSUP: provenance signature verification is unavailable".into());
    }
    publish_package(root, opts, workspaces, registry, None)
}

fn publish_package(
    root: &Path,
    opts: &Options,
    workspaces: &[PathBuf],
    registry: Option<(&str, &Config)>,
    bound_target: Option<&Url>,
) -> Result<Report, String> {
    if root.is_file() && (bound_target.is_some() || opts.registry_scope.is_some()) {
        return Err("EMANIFESTMISMATCH: expected a package directory".into());
    }
    if root.is_file() {
        return publish_tarball(root, opts, registry);
    }
    let dry = registry.is_none();
    let (manifest, _, _) = check_manifest(root, opts)?;
    let endpoint = registry
        .map(|(raw, config)| endpoint(raw, config, &manifest, opts))
        .transpose()?;
    if let Some(scope) = opts.registry_scope.as_deref() {
        scoped::check_name(scope, &manifest)?;
        if let (Some((raw, config)), Some((base, target))) = (registry, &endpoint) {
            scoped::authorize(scope, raw, config, base, target, opts.stage)?;
        }
    }
    if let Some(expected) = bound_target
        && endpoint.as_ref().map(|(_, target)| target) != Some(expected)
    {
        return Err("EMANIFESTMISMATCH: package changed during identity exchange".into());
    }
    lifecycle(root, &manifest, "prepublishOnly", opts, dry)?;
    let mut package = Package::load(root)
        .map_err(|e| e.to_string())?
        .with_script_context(opts.command(), opts.script_shell.clone());
    package.script_notice = opts.script_notice;
    let options = PackOptions {
        destination: root.to_owned(),
        workspace_prefix: opts.workspace_prefix.clone(),
        global_ignore_file: opts.global_ignore_file.clone(),
        dry_run: dry,
        ignore_scripts: opts.ignore_scripts,
        foreground: opts.foreground,
    };
    let mut archive = package
        .archive(&options, workspaces)
        .map_err(|e| e.to_string())?;
    // Hooks can change publishConfig or introduce forbidden project policy.
    let (manifest, tag, access) = check_manifest(root, opts)?;
    if let Some(scope) = opts.registry_scope.as_deref() {
        scoped::check_name(scope, &manifest)?;
    }
    // Normalize repository metadata for the registry without touching the
    // packed bytes or the source package.json.
    let mut changes = Vec::new();
    let mut metadata = PackageJson::from_content(manifest.clone())?;
    if manifest.get("repository").is_some() {
        metadata.fix_with_changes(false, false, Some(&mut changes))?;
        changes.retain(|s| s.starts_with("\"repository\"") || s.starts_with("\"repository.url\""));
    }
    let mut transparency_log_url = None;
    if let (Some((_, config)), Some((base, target))) = (registry, endpoint) {
        let mut final_manifest = manifest.clone();
        final_manifest
            .as_object_mut()
            .unwrap()
            .shift_remove("patchedDependencies");
        if final_manifest != archive.manifest
            || manifest["name"] != archive.contents["name"]
            || manifest["version"] != archive.contents["version"]
        {
            return Err("EMANIFESTMISMATCH: manifest changed during packing".into());
        }
        let (_, confirmed) = self::endpoint(base.as_str(), config, &manifest, opts)?;
        if confirmed != target {
            return Err("EMANIFESTMISMATCH: package name changed during packing".into());
        }
        prepare_directory_metadata(&mut archive)?;
        if let Some(repository) = metadata.content.get("repository") {
            archive.manifest["repository"] = repository.clone();
        }
        transparency_log_url = upload(&mut archive, opts, config, &base, &target, &tag, &access)?;
    }
    lifecycle(root, &manifest, "publish", opts, dry)?;
    lifecycle(root, &manifest, "postpublish", opts, dry)?;
    // The final manifest includes changes from postpack. Use it for preview
    // diagnostics just as we do for the tag and access level. An upload still
    // requires the packed metadata and explicit destination to agree.
    let (publish_registry, config_warnings) = publish_config(&manifest);
    Ok(Report {
        transparency_log_url,
        publish_registry,
        config_warnings,
        changes,
        tag,
        access,
        contents: archive.contents,
    })
}

/// Mirror package-json's prepare step without mixing files from after postpack
/// into the registry document. Leave the tarball and upload policy unchanged.
fn prepare_directory_metadata(archive: &mut Archive) -> Result<(), String> {
    let mut files = archive.contents["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|file| file["path"].as_str())
        .collect::<Vec<_>>();
    files.sort_unstable();
    if archive.manifest["contributors"].is_null()
        && files.contains(&"AUTHORS")
        && let Some(text) = archive.packed_text("AUTHORS").map_err(|e| e.to_string())?
    {
        archive.manifest["contributors"] = Value::Array(
            text.lines()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.starts_with('#'))
                .map(Value::from)
                .collect(),
        );
    }
    if archive.manifest["readme"]
        .as_str()
        .is_none_or(str::is_empty)
        && let Some(name) = files
            .iter()
            .find(|file| {
                matches!(
                    file.to_ascii_lowercase().as_str(),
                    "readme.md" | "readme.markdown" | "readme.mdown" | "readme.mkd"
                )
            })
            .or_else(|| {
                files
                    .iter()
                    .find(|file| file.eq_ignore_ascii_case("readme"))
            })
        && let Some(text) = archive.packed_text(name).map_err(|e| e.to_string())?
    {
        archive.manifest["readme"] = text.into();
        archive.manifest["readmeFilename"] = (*name).into();
    }
    // npm prepares directory metadata after loading AUTHORS and README.
    // Normalize only these fields so packing cannot rewrite unrelated metadata.
    if !archive.manifest["author"].is_null()
        || archive.manifest["contributors"].is_array()
        || archive.manifest["readme"].is_string()
    {
        let mut fields = json!({});
        for key in [
            "name",
            "version",
            "author",
            "contributors",
            "readme",
            "description",
        ] {
            if let Some(value) = archive.manifest.get(key) {
                fields[key] = value.clone();
            }
        }
        let mut pkg = PackageJson::from_content(fields)?;
        pkg.normalize_steps(&["normalizeData"], None)?;
        for key in ["author", "contributors", "description"] {
            if let Some(value) = pkg.content.get_mut(key) {
                archive.manifest[key] = value.take();
            }
        }
    }
    Ok(())
}

/// Only the explicit command-line registry can receive bytes. Neither scoped
/// defaults nor publishConfig may silently change the upload destination.
fn endpoint(
    raw: &str,
    config: &Config,
    manifest: &Value,
    opts: &Options,
) -> Result<(Url, Url), String> {
    let (base, target) = destination(raw, config, manifest, opts)?;
    authorize(config, &target, opts.stage, !opts.verifies_file())?;
    Ok((base, target))
}

fn destination(
    raw: &str,
    config: &Config,
    manifest: &Value,
    opts: &Options,
) -> Result<(Url, Url), String> {
    let stage = opts.stage;
    if opts.verifies_file() && (stage || !raw.starts_with("https://")) {
        return Err("EREGISTRY: supplied provenance requires direct HTTPS publishing".into());
    }
    if config.offline() {
        return Err("ENOTCACHED: publish requires network access".into());
    }
    if opts.signs()
        && (raw.trim_end_matches('/') != "https://registry.npmjs.org"
            || config.source("provenance") != Some(modpkg_config::Source::Cli)
            || config.get("provenance") != Some("true")
            || config.get("cafile").is_some())
    {
        return Err("EUSAGE: signing requires an explicit public npm publication".into());
    }
    if (config.get("provenance") == Some("true") && !opts.signs())
        || config
            .get("provenance-file")
            .is_some_and(|v| !matches!(v, "null" | ""))
    {
        return Err("ENOTSUP: provenance publishing is unavailable".into());
    }
    let user_bound = config.source("registry") != Some(modpkg_config::Source::Cli);
    if (user_bound && (user_registry(config) != Some(raw) || opts.signs() || opts.verifies_file()))
        || config.interpolated("registry")
        || config.get("registry").map(|s| s.trim_end_matches('/'))
            != Some(raw.trim_end_matches('/'))
    {
        return Err("EREGISTRY: publish requires an explicit --registry".into());
    }
    if config.get("otp").is_some_and(|v| !matches!(v, "null" | ""))
        && (stage || !raw.starts_with("https://"))
    {
        return Err("ENOTSUP: OTP requires HTTPS and a direct publish".into());
    }
    if manifest.get("private").is_some() && manifest["private"] != false {
        return Err("EPRIVATE: refusing private package".into());
    }
    if let Some(settings) = manifest.get("publishConfig") {
        let settings = settings.as_object().ok_or("Invalid publishConfig")?;
        // npm warns for unknown extension keys. Never silently ignore a
        // supported policy, credential, scoped option or registry setting.
        if settings.keys().any(|key| {
            if key == "provenance-file"
                && opts.verifies_file()
                && settings[key].as_str().map(Path::new) == opts.provenance_file.as_deref()
            {
                return false;
            }
            if matches!(key.as_str(), "access" | "tag" | "registry") {
                return false;
            }
            let lower = key.to_ascii_lowercase();
            key.is_empty()
                || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                || modpkg_config::valid_option(&lower)
                || ["auth", "password", "token", "secret", "provenance", "otp"]
                    .iter()
                    .any(|part| lower.contains(part))
        }) {
            return Err("ENOTSUP: unsupported publishConfig setting".into());
        }
        if let Some(value) = settings.get("registry")
            && value.as_str().map(|v| v.trim_end_matches('/')) != Some(raw.trim_end_matches('/'))
        {
            return Err(
                "EREGISTRY: publishConfig registry does not match explicit registry".into(),
            );
        }
    }
    let invalid = "EREGISTRY: expected a credential-free HTTPS registry URL";
    validate_remote_url(raw).map_err(|_| invalid)?;
    let base = Url::parse(&format!("{}/", raw.trim_end_matches('/'))).map_err(|_| invalid)?;
    let name = manifest["name"].as_str().ok_or("Missing package name")?;
    let spec = resolve(Some(name), "*", Path::new(".")).map_err(|_| "Invalid package name")?;
    let escaped = spec.escaped_name.ok_or("Invalid package name")?;
    let route = if stage {
        format!("-/stage/package/{escaped}")
    } else {
        escaped
    };
    let target = base.join(&route).map_err(|_| invalid)?;
    if target.origin() != base.origin() || !target.path().starts_with(base.path()) {
        return Err(invalid.into());
    }
    if user_bound {
        if config.registry_for(name) != raw {
            return Err("EREGISTRY: selected scope does not match user registry".into());
        }
        scoped::authorize_routes(config, &base, &target, stage)?;
    }
    Ok((base, target))
}

fn authorize(
    config: &Config,
    target: &Url,
    stage: bool,
    anonymous_loopback: bool,
) -> Result<(), String> {
    let anonymous = public_metadata(target.as_str(), config)
        .map_err(|_| "ENEEDAUTH: invalid registry credentials")?;
    if anonymous
        && !modpkg_npm_registry_fetch::publication_identity(target, config, stage)
            .map_err(|_| "ENEEDAUTH: invalid registry identity")?
        && !(anonymous_loopback
            && matches!(target.host_str(), Some("127.0.0.1" | "[::1]" | "localhost")))
    {
        return Err("ENEEDAUTH: scoped credentials required for publishing".into());
    }
    Ok(())
}

#[cfg(test)]
fn build_metadata(
    base: &Url,
    archive: &Archive,
    opts: &Options,
    tag: &str,
    access: &str,
) -> Result<Vec<u8>, String> {
    prepare_metadata(base, archive, opts, tag, access).map(|(payload, _)| payload)
}

fn prepare_metadata(
    base: &Url,
    archive: &Archive,
    opts: &Options,
    tag: &str,
    access: &str,
) -> Result<(Vec<u8>, Option<String>), String> {
    let root = metadata_document(base, archive, opts, tag, access)?;
    #[cfg(feature = "sigstore-tuf")]
    let root = match &opts.supplied_provenance {
        Some(bundle) if opts.verifies_file() => {
            provenance::attach(root, bundle.verify(archive)?, tag)?
        }
        Some(_) => return Err("EUSAGE: mismatched provenance file".into()),
        None => root,
    };
    #[cfg(feature = "sigstore-tuf")]
    let (root, transparency_log_url) = match &opts.signing {
        Some(signing) if opts.signs() && access == "public" => {
            let (bundle, url) = signing.sign(archive)?;
            (provenance::attach(root, &bundle, tag)?, Some(url))
        }
        Some(_) => return Err("EUSAGE: invalid signing policy".into()),
        None => (root, None),
    };
    #[cfg(not(feature = "sigstore-tuf"))]
    let transparency_log_url = None;
    let payload = serde_json::to_vec(&root).map_err(|_| "Invalid publish metadata")?;
    Ok((payload, transparency_log_url))
}

fn metadata_document(
    base: &Url,
    archive: &Archive,
    opts: &Options,
    tag: &str,
    access: &str,
) -> Result<Value, String> {
    let mut manifest = archive.manifest.clone();
    let fields = manifest.as_object_mut().ok_or("Invalid manifest")?;
    fields.shift_remove("patchedDependencies");
    if let Some(version) = &opts.npm_version {
        fields.insert("_npmVersion".into(), version.clone().into());
    }
    if let Some(version) = &opts.node_version {
        fields.insert("_nodeVersion".into(), version.clone().into());
    }
    let name = manifest["name"]
        .as_str()
        .ok_or("Missing package name")?
        .to_owned();
    let version = manifest["version"]
        .as_str()
        .and_then(modpkg_node_semver::clean)
        .ok_or("EBADSEMVER")?;
    let filename = format!("{name}-{version}.tgz");
    let tarball = base
        .join(&format!("{name}/-/{filename}"))
        .map_err(|_| "Invalid tarball location")?;
    manifest["version"] = version.clone().into();
    manifest["_id"] = format!("{name}@{version}").into();
    // npm writes a legacy mirror URI into the metadata. Always use the
    // configured registry transport for the upload itself.
    let uri = tarball.as_str().replacen("https://", "http://", 1);
    if !manifest["dist"].is_object() {
        manifest["dist"] = json!({});
    }
    manifest["dist"]["integrity"] = archive.contents["integrity"].clone();
    manifest["dist"]["shasum"] = archive.contents["shasum"].clone();
    manifest["dist"]["tarball"] = uri.into();
    let mut root = json!({"_id":name,"name":name,"dist-tags":{(tag):version},"versions":{(version):manifest},
        "access":(access!="default").then_some(access),
        "_attachments":{(filename):{"content_type":"application/octet-stream","data":STANDARD.encode(&archive.data),"length":archive.data.len()}}});
    if let Some(description) = manifest.get("description") {
        root["description"] = description.clone()
    }
    Ok(root)
}

/// Check existing versions before either staging or publishing. Only a missing
/// packument is treated as a first publish. Do not upload on transport errors.
fn check_registry_versions(
    base: &Url,
    config: &Config,
    manifest: &Value,
    implicit_tag: bool,
) -> Result<(), String> {
    let name = manifest["name"].as_str().ok_or("Missing package name")?;
    let version = SemVer::parse(manifest["version"].as_str().ok_or("Missing version")?)
        .map_err(|_| "EBADSEMVER")?;
    let spec = resolve(Some(name), "*", Path::new(".")).map_err(|_| "Invalid package name")?;
    let target = modpkg_npm_registry_fetch::endpoint(
        base.as_str(),
        spec.escaped_name.as_deref().ok_or("Invalid package name")?,
    )?;
    let bytes = match modpkg_npm_registry_fetch::publication_versions(&target, config) {
        Err(e) if e.to_string().starts_with("E404:") => return Ok(()),
        result => result.map_err(|e| e.to_string())?,
    };
    let doc: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid registry response")?;
    // An empty object or an empty versions table is also a first publish.
    if doc == json!({}) || doc == json!({"versions": {}}) {
        return Ok(());
    }
    if doc["name"] != name {
        return Err("EMANIFESTMISMATCH: unexpected registry package".into());
    }
    let Some(entries) = doc.get("versions") else {
        return Ok(());
    };
    let mut highest = None;
    for (key, data) in entries.as_object().ok_or("Invalid registry versions")? {
        let prior = SemVer::parse(key).map_err(|_| "Invalid registry version")?;
        if prior == version {
            return Err(format!(
                "You cannot publish over the previously published versions: {version}."
            ));
        }
        if prior.prerelease.is_empty()
            && data["deprecated"] != true
            && data["deprecated"].as_str().is_none_or(str::is_empty)
            && highest.as_ref().is_none_or(|v| &prior > v)
        {
            highest = Some(prior);
        }
    }
    if implicit_tag
        && let Some(previous) = highest
        && previous > version
    {
        return Err(format!(
            "Cannot implicitly apply the \"latest\" tag because previously published version {previous} is higher than the new version {version}. You must specify a tag using --tag."
        ));
    }
    Ok(())
}

// Keep the typed registry error available until the CLI display boundary.
fn upload_metadata(
    target: &Url,
    config: &Config,
    payload: &[u8],
    stage: bool,
) -> std::io::Result<Vec<u8>> {
    publish_json(target, config, payload, stage)
}

fn upload(
    archive: &mut Archive,
    opts: &Options,
    config: &Config,
    base: &Url,
    target: &Url,
    tag: &str,
    access: &str,
) -> Result<Option<String>, String> {
    // Reject a mismatched signed artifact before contacting the packument
    // endpoint. Ordinary publishes defer metadata allocation until after GET.
    let payload = opts
        .verifies_file()
        .then(|| prepare_metadata(base, archive, opts, tag, access))
        .transpose()?;
    // npm publish --force skips the version lookup. Destination, access,
    // identity and private-package checks have already run in endpoint().
    if !opts.force || opts.stage {
        check_registry_versions(
            base,
            config,
            &archive.manifest,
            opts.tag.is_none()
                && opts.default_tag.is_none()
                && archive.manifest["publishConfig"]["tag"].is_null(),
        )?;
    }
    let (payload, transparency_log_url) = match payload {
        Some(bytes) => bytes,
        None => prepare_metadata(base, archive, opts, tag, access)?,
    };
    finish_upload(
        archive,
        target,
        opts.stage,
        &payload,
        transparency_log_url,
        |url, body, stage| upload_metadata(url, config, body, stage),
    )
}

fn finish_upload(
    archive: &mut Archive,
    target: &Url,
    stage: bool,
    payload: &[u8],
    transparency_log_url: Option<String>,
    send: impl FnOnce(&Url, &[u8], bool) -> std::io::Result<Vec<u8>>,
) -> Result<Option<String>, String> {
    let bytes = send(target, payload, stage).map_err(|e| e.to_string())?;
    if stage {
        let reply: Value =
            serde_json::from_slice(&bytes).map_err(|_| "Invalid stage response after upload")?;
        if reply.is_object() && reply["stageId"].is_null() {
            return Ok(None);
        }
        let id = reply["stageId"]
            .as_str()
            .filter(|id| {
                !id.is_empty()
                    && id.len() <= 128
                    && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            })
            .ok_or("Missing or invalid stage ID after upload")?;
        archive.contents["stageId"] = id.into();
    }
    Ok(transparency_log_url)
}

// npm publish <tarball> uses the supplied bytes and skips all directory hooks.
fn read_tarball(path: &Path) -> Result<Archive, String> {
    let metadata = path.symlink_metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > 256 * 1024 * 1024 {
        return Err("Expected a regular package archive up to 256 MiB".into());
    }
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let (contents, manifest) =
        modpkg_libnpmpack::inspect_manifest(&data).map_err(|e| e.to_string())?;
    if manifest.get("patchedDependencies").is_some() {
        return Err("Refusing to publish an archive containing patchedDependencies".into());
    }
    if contents["files"].as_array().is_some_and(|files| {
        files.iter().any(|file| {
            file["path"]
                .as_str()
                .is_some_and(|p| p.split('/').any(|part| part.eq_ignore_ascii_case(".npmrc")))
        })
    }) {
        return Err("Refusing to publish an archive containing .npmrc".into());
    }
    Ok(Archive {
        contents,
        manifest,
        data,
    })
}

fn publish_tarball(
    path: &Path,
    opts: &Options,
    registry: Option<(&str, &Config)>,
) -> Result<Report, String> {
    let mut archive = read_tarball(path)?;
    let (tag, access) = settings(path, &archive.manifest, opts)?;
    let mut transparency_log_url = None;
    if let Some((raw, config)) = registry {
        let (base, target) = endpoint(raw, config, &archive.manifest, opts)?;
        transparency_log_url = upload(&mut archive, opts, config, &base, &target, &tag, &access)?;
    }
    let (publish_registry, config_warnings) = publish_config(&archive.manifest);
    Ok(Report {
        transparency_log_url,
        publish_registry,
        config_warnings,
        changes: Vec::new(),
        tag,
        access,
        contents: archive.contents,
    })
}

#[cfg(test)]
mod upstream;
