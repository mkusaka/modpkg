//! Public registry metadata path from pacote/lib/registry.js.
pub mod attestations;
mod release_age_exclude;
use modpkg_config::Config;
use modpkg_npm_package_arg::{Kind, resolve};
use modpkg_npm_pick_manifest::{Options, pick_manifest_with_key};
use modpkg_ssri::{Hash, Integrity};
use serde_json::Value;
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

fn cutoff(c: &Config, name: &str, now: i64) -> Result<Option<i64>, String> {
    if release_age_exclude::excluded(Some(name), &c.min_release_age_exclude())? {
        return Ok(None);
    }
    if c.source("before") >= c.source("min-release-age") {
        return match c.get("before") {
            Some(v) if v != "null" => modpkg_config::typed_field::timestamp(v)
                .map(Some)
                .ok_or_else(|| "invalid before timestamp".into()),
            _ => Ok(None),
        };
    }
    let days = c.get("min-release-age").unwrap_or("0");
    if days == "null" {
        return Ok(None);
    }
    let days = modpkg_config::typed_field::number(days)
        .and_then(|n| n.as_f64())
        .filter(|v| *v >= 0.0)
        .ok_or("invalid min-release-age")?;
    if days == 0.0 {
        return Ok(None);
    }
    // Match Config::flat_at and Date's final millisecond truncation.
    // Truncating the elapsed duration first admits a newer release.
    Ok(Some((now as f64 - 86_400_000.0 * days) as i64))
}

fn integrity(dist: &Value) -> Result<String, String> {
    if let Some(s) = dist["integrity"].as_str() {
        Integrity::parse(s).map_err(|e| e.to_string())?;
        return Ok(s.to_owned());
    }
    let hex = dist["shasum"]
        .as_str()
        .filter(|s| s.len() == 40 && s.is_ascii())
        .ok_or("EINTEGRITY: missing package digest")?;
    let digest = (0..40)
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "EINTEGRITY: invalid package shasum")?;
    Ok(Hash {
        algorithm: "sha1".into(),
        digest,
    }
    .to_string())
}

// A lock may supply a SHA-512 pin for older registry documents with no
// digest fields. Never substitute it for a present but invalid field.
fn archive_integrity(dist: &Value, expected: Option<&Integrity>) -> Result<String, String> {
    if dist.get("integrity").is_none()
        && dist.get("shasum").is_none()
        && let Some(pin) = expected.filter(|pin| pin.preferred().algorithm == "sha512")
    {
        return Ok(pin.to_string());
    }
    integrity(dist)
}

pub use modpkg_npm_registry_fetch::metadata::{index_packument, packument};
pub fn pick_options(config: &Config, name: &str) -> Result<Options, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis() as i64;
    Ok(Options {
        before: cutoff(config, name, now)?,
        default_tag: config
            .get("tag")
            .filter(|s| !s.is_empty())
            .unwrap_or("latest")
            .into(),
        node_version: config.get("node-version").map(String::from),
        npm_version: config.get("npm-version").map(String::from),
        ..Default::default()
    })
}

pub fn manifest(config: &Config, name: &str, spec: &str) -> Result<Value, String> {
    // Installers use the persistent full-document index so that offline
    // commands can reuse the same record for selection and display.
    RegistryFetcher::new(config, name, spec, None)?
        .with_full_metadata()
        .select(true)
}

/// Resolve a version using the same metadata snapshot that was audited.
pub fn from_packument(
    pack: &Value,
    name: &str,
    spec: &str,
    opts: &Options,
) -> Result<Value, String> {
    select_manifest(pack, name, spec, opts, &mut None, true, None)
}

/// Error context for callers inspecting a rejected package. These fields
/// contain untrusted manifest text, so CLI errors expose only the error code.
pub struct ManifestMismatch {
    pub expected: Value,
    pub found: String,
    pub message: String,
}

fn select_manifest(
    pack: &Value,
    name: &str,
    spec: &str,
    opts: &Options,
    mismatch: &mut Option<ManifestMismatch>,
    require_archive: bool,
    archive_pin: Option<&Integrity>,
) -> Result<Value, String> {
    let (key, mut selected) = pick_manifest_with_key(pack, spec, opts)
        .map_err(|e| format!("{}: {}", e.code, e.message))?;
    let v = selected["version"]
        .as_str()
        .ok_or("EMANIFESTMISMATCH: missing version")?;
    let picked = format!("{}@{v}", selected["name"].as_str().unwrap_or("undefined"));
    *mismatch = if selected["name"] != name {
        Some(ManifestMismatch {
            expected: name.into(),
            message: format!(
                "{name} registry manifest has mismatched package name: expected {name} but got {picked}"
            ),
            found: picked,
        })
    } else if let Some(id) = selected["_id"].as_str().filter(|id| *id != picked) {
        Some(ManifestMismatch {
            message: format!(
                "{picked} registry manifest has mismatched id: expected {picked} but got {id}"
            ),
            expected: picked.into(),
            found: id.into(),
        })
    } else if key != v {
        Some(ManifestMismatch {
            expected: serde_json::json!([key]),
            message: format!(
                "{picked} registry manifest has mismatched version: listed in the packument as {key}"
            ),
            found: picked,
        })
    } else {
        None
    };
    if mismatch.is_some() {
        return Err(format!("EMANIFESTMISMATCH: {name}"));
    }
    let published = &pack["versions"][v]["dist"];
    if published != &selected["dist"]
        && !(opts.include_staged
            && pack["stagedVersions"]["versions"][v]["dist"] == selected["dist"])
    {
        return Err(format!("EMANIFESTMISMATCH: {name}"));
    }
    // A metadata-only inspection can succeed even when nothing was
    // published. Never accept archive references from the manifest root.
    if !require_archive && selected["dist"]["tarball"].is_null() {
        for field in ["resolved", "integrity", "_resolved", "_integrity"] {
            selected.as_object_mut().unwrap().shift_remove(field);
        }
        let dist = &selected["dist"];
        if !dist.is_null() && !unsigned_without_digest(dist) {
            selected["integrity"] = integrity(&selected["dist"])?.into();
        }
        return Ok(selected);
    }
    let dist = &selected["dist"];
    let resolved = dist["tarball"]
        .as_str()
        .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
        .ok_or_else(|| format!("Invalid package manifest: no `dist.tarball` field ({name})"))?
        .to_string();
    // An unsigned archive may predate registry digests. Only a standalone
    // fetcher may compute one on first extraction. Install planning, lock
    // consumers and signature checks still require independent metadata.
    if !require_archive && unsigned_without_digest(dist) {
        for field in ["integrity", "_integrity"] {
            selected.as_object_mut().unwrap().shift_remove(field);
        }
    } else {
        selected["integrity"] = archive_integrity(dist, archive_pin)?.into();
    }
    selected["resolved"] = resolved.into();
    Ok(selected)
}

fn unsigned_without_digest(dist: &Value) -> bool {
    dist.is_object()
        && dist.get("integrity").is_none()
        && dist.get("shasum").is_none()
        && dist.get("signatures").is_none()
        && dist.get("attestations").is_none()
}

// npm/pacote lib/registry.js uses normalizeSteps without _attributes.
// pick_manifest_with_key already normalized bin, and a registry record
// has no local directory from which to discover more executables.
fn normalize_record(record: Value, pack: &Value) -> Result<Value, String> {
    let mut package = modpkg_package_json::PackageJson::from_content(record)?;
    // RegistryFetcher runs PackageJson.normalize without _attributes.
    // Its bin pass follows pick-manifest's npm-normalize-package-bin,
    // which leaves colons in targets. A registry record has no binDir.
    if package.content.get("bin").is_some() {
        package.normalize_steps(&["bin"], None)?;
    }
    package.sync_normalize()?;
    // Keep the original JSON value after pick-manifest has accepted the
    // publication date. Verification checks the registry record separately.
    if let Some(version) = package.content["version"].as_str() {
        let time = &pack["time"][version];
        if crate::truthy(time) {
            package.content["_time"] = time.clone();
        }
    }
    Ok(package.content)
}

/// In-memory packuments scoped to a single immutable configuration. A
/// different registry credential set always gets a separate cache.
pub struct PackumentCache<'a> {
    config: &'a Config,
    documents: Mutex<HashMap<String, Arc<Value>>>,
}
impl<'a> PackumentCache<'a> {
    pub fn new(config: &'a Config) -> Self {
        Self {
            config,
            documents: Mutex::default(),
        }
    }
    pub fn fetcher(
        &'a self,
        name: &str,
        spec: &str,
        expected: Option<&str>,
    ) -> Result<RegistryFetcher<'a>, String> {
        let mut f = RegistryFetcher::new(self.config, name, spec, expected)?;
        f.cache = Some(self);
        Ok(f)
    }
    pub fn get(&self, key: &str) -> Option<Arc<Value>> {
        self.documents
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .cloned()
    }
    pub fn insert(&self, key: String, pack: Arc<Value>) {
        self.documents
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, pack);
    }
}

/// Structured signature failure details. Like registry response bodies,
/// signature and URL fields are untrusted data, not terminal output.
pub struct SignatureFailure {
    pub error: super::signatures::VerifyError,
    pub resolved: String,
    pub integrity: String,
}

/// A single registry request. Resolve, inspect and extract refer to the same
/// metadata snapshot, even when the registry changes between calls.
pub struct RegistryFetcher<'a> {
    config: &'a Config,
    name: String,
    spec: String,
    from: String,
    url: String,
    expected: Option<Integrity>,
    options: Options,
    verification_keys: Option<&'a [Value]>,
    signature_failure: Option<SignatureFailure>,
    attestation_policy: Option<attestations::Verification<'a>>,
    attestation_failure: Option<attestations::Failure>,
    mismatch: Option<ManifestMismatch>,
    metadata: Option<Arc<Value>>,
    cache: Option<&'a PackumentCache<'a>>,
    full: bool,
    allow_git_ignore: bool,
    package: Option<Value>,
}

impl<'a> RegistryFetcher<'a> {
    pub fn new(
        config: &'a Config,
        name: &str,
        spec: &str,
        expected: Option<&str>,
    ) -> Result<Self, String> {
        let request = resolve(Some(name), spec, Path::new(".")).map_err(|e| e.to_string())?;
        let request = release_age_exclude::trusted_spec(&request);
        if !matches!(request.kind, Kind::Tag | Kind::Version | Kind::Range) {
            return Err("ENOTSUP: expected registry package".into());
        }
        let name = request
            .name
            .as_deref()
            .ok_or("missing registry package name")?;
        let escaped = request
            .escaped_name
            .as_deref()
            .ok_or("invalid package name")?;
        let url = modpkg_npm_registry_fetch::endpoint(config.registry_for(name), escaped)?;
        let spec = request.fetch_spec.as_deref().unwrap_or(&request.raw_spec);
        // Fetcher.from uses rawSpec, while version selection uses fetchSpec.
        let raw = match request.raw_spec.as_str() {
            "" => "*",
            raw => raw,
        };
        let options = pick_options(config, name)?;
        Ok(Self {
            config,
            name: name.to_owned(),
            from: format!("{name}@{raw}"),
            spec: if spec.is_empty() {
                "*".into()
            } else {
                spec.into()
            },
            url: url.into(),
            expected: expected
                .map(Integrity::parse)
                .transpose()
                .map_err(|e| e.to_string())?,
            metadata: None,
            cache: None,
            full: config.offline() || config.prefer_offline() || options.before.is_some(),
            options,
            verification_keys: None,
            signature_failure: None,
            attestation_policy: None,
            attestation_failure: None,
            mismatch: None,
            allow_git_ignore: false,
            package: None,
        })
    }
    /// Keys are supplied by the caller for this exact registry. Verify
    /// each provided signature before caching the selected manifest.
    pub fn with_verification(mut self, keys: &'a [Value]) -> Self {
        self.package = None;
        self.signature_failure = None;
        self.verification_keys = Some(keys);
        self.with_full_metadata()
    }
    /// Enable attestation checks using the caller's trusted verifier and
    /// registry key set. Every advertised bundle must pass before exposing
    /// the manifest. A cached unverified manifest is always discarded.
    pub fn with_attestation_verification(
        mut self,
        keys: &'a [Value],
        provider: &'a dyn attestations::SigstoreVerifier,
    ) -> Self {
        self.package = None;
        self.attestation_failure = None;
        self.attestation_policy = Some(attestations::Verification { keys, provider });
        self.with_full_metadata()
    }
    pub fn attestation_failure(&self) -> Option<&attestations::Failure> {
        self.attestation_failure.as_ref()
    }
    pub fn manifest_mismatch(&self) -> Option<&ManifestMismatch> {
        self.mismatch.as_ref()
    }
    pub fn signature_failure(&self) -> Option<&SignatureFailure> {
        self.signature_failure.as_ref()
    }
    pub fn with_avoid(mut self, avoid: &str) -> Self {
        self.package = None;
        self.options.avoid = Some(avoid.into());
        self
    }
    pub fn with_staged(mut self) -> Self {
        self.package = None;
        self.options.include_staged = true;
        self.with_full_metadata()
    }
    /// Preserve .gitignore alongside .npmignore during extraction.
    pub fn with_git_ignore(mut self, allow: bool) -> Self {
        self.allow_git_ignore = allow;
        self
    }

    pub fn with_full_metadata(mut self) -> Self {
        if !self.full {
            self.metadata = None;
            self.package = None;
            self.full = true;
        }
        self
    }
    pub fn full_metadata(&self) -> bool {
        self.full
    }

    fn load(&mut self) -> Result<Arc<Value>, String> {
        // A corgi 404 changes the Accept header, not the original cache key.
        let kind = if self.full { "full" } else { "corgi" };
        let key = format!("{kind}:{}", self.url);
        loop {
            if let Some(hit) = self.cache.and_then(|cache| cache.get(&key)) {
                return Ok(hit);
            }
            if self.full
                && (self.cache.is_none() || self.config.offline() || self.config.prefer_offline())
            {
                use modpkg_npm_registry_fetch::metadata::pacote_packument;
                return pacote_packument(&self.url, self.config).map(Arc::new);
            }
            match modpkg_npm_registry_fetch::metadata::request_packument(
                &self.url,
                self.config,
                self.full,
            ) {
                Ok((pack, cacheable)) => {
                    let pack = Arc::new(pack);
                    if cacheable && let Some(cache) = self.cache {
                        cache.insert(key, pack.clone());
                    }
                    return Ok(pack);
                }
                Err(e)
                    if !self.full
                        && e.get_ref()
                            .and_then(|detail| {
                                detail
                                    .downcast_ref::<modpkg_npm_registry_fetch::errors::HttpError>()
                            })
                            .is_some_and(|http| http.status.as_u16() == 404) =>
                {
                    self.full = true;
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }
    pub fn packument(&mut self) -> Result<&Value, String> {
        if self.metadata.is_none() {
            self.metadata = Some(self.load()?);
        }
        Ok(self.metadata.as_deref().unwrap())
    }
    fn select(&mut self, require_archive: bool) -> Result<Value, String> {
        self.packument()?;
        self.signature_failure = None;
        self.attestation_failure = None;
        self.mismatch = None;
        let mut selected = select_manifest(
            self.metadata.as_ref().unwrap(),
            &self.name,
            &self.spec,
            &self.options,
            &mut self.mismatch,
            require_archive || self.expected.is_some(),
            // Verification requires the publisher's own signed metadata.
            if self.verification_keys.is_none() && self.attestation_policy.is_none() {
                self.expected.as_ref()
            } else {
                None
            },
        )?;
        // Verification can inspect metadata without a tarball. It must
        // never rely on a digest computed later from a downloaded archive.
        if (self.verification_keys.is_some() || self.attestation_policy.is_some())
            && !selected["dist"].is_null()
            && !selected["integrity"].is_string()
        {
            return Err("EINTEGRITY: missing package digest".into());
        }
        if let Some(keys) = self.verification_keys {
            let published = self.metadata.as_ref().unwrap()["time"]
                [selected["version"].as_str().unwrap()]
            .as_str();
            if let Err(error) = super::signatures::verify(&selected, keys, published) {
                // Do not echo registry-supplied signature values to the CLI.
                let reason = format!("{}: registry signature verification failed", error.code);
                self.signature_failure = Some(SignatureFailure {
                    error,
                    resolved: selected["resolved"].as_str().unwrap_or_default().into(),
                    integrity: selected["integrity"].as_str().unwrap().into(),
                });
                return Err(reason);
            }
        }
        if let Some(mut pinned) = self.expected.clone() {
            let declared = Integrity::parse(selected["integrity"].as_str().unwrap())
                .map_err(|e| e.to_string())?;
            pinned
                .merge(&declared)
                .map_err(|e| format!("EINTEGRITY: {e}"))?;
            selected["integrity"] = pinned.to_string().into();
        }
        Ok(selected)
    }
    /// Inspect the registry's own metadata, as in pacote manifest. An
    /// unverified record is for display only. Never store a mismatched
    /// identity in the cache used by resolve, tarball or extract.
    pub fn inspect_manifest(&mut self) -> Result<Value, String> {
        let error = match self.manifest() {
            Ok(record) => return Ok(record.clone()),
            Err(error) => error,
        };
        if self.expected.is_some()
            || self.verification_keys.is_some()
            || self.attestation_policy.is_some()
            || self.mismatch.is_none()
        {
            return Err(error);
        }
        let pack = self.metadata.as_ref().ok_or_else(|| error.clone())?;
        let (_, mut record) = pick_manifest_with_key(pack, &self.spec, &self.options)
            .map_err(|e| format!("{}: {}", e.code, e.message))?;
        let name = record["name"].as_str().ok_or_else(|| error.clone())?;
        let version = record["version"].as_str().ok_or(error)?;
        record["_id"] = format!("{name}@{version}").into();
        if record["dist"].is_object() {
            record["_from"] = self.from.clone().into();
        }
        let fields = record.as_object_mut().unwrap();
        for key in [
            "_attestationBundles",
            "_attestations",
            "_signatures",
            "_resolved",
            "_integrity",
            "resolved",
            "integrity",
        ] {
            fields.shift_remove(key);
        }
        normalize_record(record, pack)
    }

    pub fn manifest(&mut self) -> Result<&Value, String> {
        if self.package.is_none() {
            // Check the supplied identity before normalization rebuilds _id.
            let selected = self.select(false)?;
            let mut pkg = normalize_record(selected, self.metadata.as_ref().unwrap())?;
            if pkg["dist"].is_object() {
                // JSON omits undefined tarballs, but keeps explicit null.
                if pkg["dist"].get("tarball").is_some() {
                    pkg["_resolved"] = pkg["resolved"].clone();
                }
                pkg["_from"] = self.from.clone().into();
            }
            if pkg["integrity"].is_string() {
                pkg["_integrity"] = pkg["integrity"].clone();
            }
            // Expose registry metadata without claiming it was verified.
            for key in ["_signatures", "_attestations", "_attestationBundles"] {
                pkg.as_object_mut().unwrap().shift_remove(key);
            }
            if !pkg["dist"]["attestations"].is_null() {
                if let Some(policy) = &self.attestation_policy {
                    match policy.bundles(self.config, &pkg, &self.spec) {
                        Ok(bundles) => pkg["_attestationBundles"] = bundles,
                        Err(failure) => {
                            let reason = format!(
                                "{}: registry attestation verification failed",
                                failure.code
                            );
                            self.attestation_failure = Some(failure);
                            return Err(reason);
                        }
                    }
                }
                if pkg["dist"]["attestations"].is_object() {
                    pkg["_attestations"] = pkg["dist"]["attestations"].clone();
                }
            }
            if pkg["dist"]["signatures"].is_array() {
                pkg["_signatures"] = pkg["dist"]["signatures"].clone();
            }
            self.package = Some(pkg);
        }
        Ok(self.package.as_ref().unwrap())
    }
    pub fn resolve(&mut self) -> Result<&str, String> {
        let name = self.name.clone();
        self.manifest()?["resolved"]
            .as_str()
            .ok_or_else(|| format!("Invalid package manifest: no `dist.tarball` field ({name})"))
    }
    pub fn tarball(&mut self) -> Result<Vec<u8>, String> {
        let original = self.resolve()?.to_owned();
        let registry = self.config.registry_for(&self.name);
        let package = self.package.as_ref().unwrap();
        if package.get("integrity").is_none() && self.expected.is_none() {
            let mode = self.config.get("replace-registry-host").unwrap_or("npmjs");
            let url = super::remote::registry_resolved(&original, registry, mode)
                .filter(|url| modpkg_npm_registry_fetch::in_registry(registry, url))
                .ok_or("EALLOWREMOTE: unpinned archive outside selected registry")?;
            return modpkg_npm_registry_fetch::get_with_config(&url, self.config)
                .map_err(|e| e.to_string());
        }
        let sri = archive_integrity(&package["dist"], self.expected.as_ref())?;
        let data = super::remote::registry_archive(self.config, registry, &original, &sri)
            .map_err(|e| e.to_string())?;
        // A stronger algorithm supplied by a registry must not override a
        // caller's weaker lock pin. Validate the two independently.
        if let Some(pin) = &self.expected {
            pin.check_data(&data).map_err(|e| e.to_string())?;
        }
        Ok(data)
    }
    /// The caller provides a fresh staging directory, as for crate::extract.
    pub fn extract(&mut self, dest: &Path) -> Result<Value, String> {
        let data = self.tarball()?;
        let package = self.package.as_ref().unwrap();
        let integrity = download_integrity(&data, &package["integrity"])?;
        let mode = super::ArchiveMode::with_manifest(self.allow_git_ignore, package);
        super::extract_with_mode(&data, dest, mode).map_err(
            |error| match super::archive_error_code(&error) {
                "ETAR" => error.to_string(),
                code => format!("{code}: {error}"),
            },
        )?;
        Ok(serde_json::json!({
            "resolved":package["resolved"],
            "integrity":integrity,
            "from":self.from
        }))
    }
}

// Named tarball writes and extraction report the same verified digest set.
pub(crate) fn download_integrity(data: &[u8], declared: &Value) -> Result<String, String> {
    let mut all = declared
        .as_str()
        .map(Integrity::parse)
        .transpose()
        .map_err(|e| e.to_string())?;
    let integrity = match all.as_mut() {
        Some(pin) if pin.preferred().algorithm == "sha512" => pin.to_string(),
        pin => {
            let strong = modpkg_ssri::from_data(data, "sha512")
                .map_err(|e| e.to_string())?
                .to_string();
            if let Some(pin) = pin {
                pin.merge(&Integrity::parse(&strong).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
                pin.to_string()
            } else {
                strong
            }
        }
    };
    Ok(integrity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        collections::BTreeMap,
        fs,
        io::{Read, Write},
        net::TcpListener,
    };

    // npm/cli 7acc3775 pacote/lib/fetcher.js defaults a falsy defaultTag
    // to latest before registry.js passes it to npm-pick-manifest.
    #[test]
    fn empty_registry_tag_prefers_latest_over_the_highest_version() {
        let tmp = tempfile::tempdir().unwrap();
        let env = BTreeMap::from([
            ("HOME".into(), tmp.path().display().to_string()),
            ("PREFIX".into(), tmp.path().display().to_string()),
        ]);
        let pack = json!({
            "name":"demo", "dist-tags":{"latest":"1.0.0","beta":"2.0.0"},
            "versions":{
                "1.0.0":{"name":"demo","version":"1.0.0"},
                "2.0.0":{"name":"demo","version":"2.0.0"}
            }
        });
        for (tag, expected) in [("", "1.0.0"), ("beta", "2.0.0")] {
            let cli = BTreeMap::from([("tag".into(), tag.into())]);
            let config = Config::load_from(tmp.path(), &env, &cli, None).unwrap();
            let options = pick_options(&config, "demo").unwrap();
            let (key, selected) = pick_manifest_with_key(&pack, "*", &options).unwrap();
            assert_eq!(key, expected);
            assert_eq!(selected["version"], expected);
        }
    }

    // npm/cli 7acc3775 workspaces/config/lib/definitions/definitions.js
    // flattens min-release-age into the same before used for registry picks.
    #[test]
    fn registry_release_cutoffs_match_flat_config_before_selecting_a_version() {
        let tmp = tempfile::tempdir().unwrap();
        let env = BTreeMap::from([
            ("HOME".into(), tmp.path().display().to_string()),
            ("PREFIX".into(), tmp.path().display().to_string()),
        ]);
        let now = 1_690_000_000_000;
        let pack = json!({
            "name":"demo", "dist-tags":{"latest":"1.1.0"},
            "versions":{"1.0.0":{"version":"1.0.0"},"1.1.0":{"version":"1.1.0"}},
            "time":{"1.1.0":"2023-07-22T04:26:40.000Z"}
        });
        for (raw, expected) in [
            ("1e-8", "1.0.0"),
            ("1.00000001", "1.0.0"),
            ("0.125000001", "1.0.0"),
            ("1e-12", "1.1.0"),
            ("0x2", "1.0.0"),
            ("0", "1.1.0"),
        ] {
            let cli = BTreeMap::from([("min-release-age".into(), raw.into())]);
            let config = Config::load_from(tmp.path(), &env, &cli, None).unwrap();
            let before = cutoff(&config, "demo", now).unwrap();
            assert_eq!(config.flat_at(now)["before"], json!(before), "{raw}");
            let options = Options {
                before,
                ..Default::default()
            };
            let (key, _) = pick_manifest_with_key(&pack, "*", &options).unwrap();
            assert_eq!(key, expected, "{raw}");
        }
    }

    #[test]
    fn source_order_and_exclusions() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(
            tmp.path().join(".npmrc"),
            "before=2000-01-01\nmin-release-age=1\nmin-release-age-exclude[]=@local/*\n",
        )
        .unwrap();
        let mut env = BTreeMap::from([
            ("HOME".into(), tmp.path().display().to_string()),
            ("PREFIX".into(), tmp.path().display().to_string()),
        ]);
        let load = |e: &BTreeMap<String, String>| {
            Config::load_from(tmp.path(), e, &BTreeMap::new(), None).unwrap()
        };
        assert_eq!(
            cutoff(&load(&env), "foo", 123).unwrap(),
            modpkg_npm_pick_manifest::timestamp("2000-01-01")
        );
        for (raw, iso) in [("2020", "2020-01-01"), ("2020-06", "2020-06-01")] {
            env.insert("npm_config_before".into(), raw.into());
            let actual = cutoff(&load(&env), "foo", 123).unwrap();
            assert_eq!(actual, modpkg_npm_pick_manifest::timestamp(iso));
        }
        env.remove("npm_config_before");
        env.insert("npm_config_min_release_age".into(), "2".into());
        let c = load(&env);
        assert_eq!(cutoff(&c, "foo", 172_800_001).unwrap(), Some(1));
        assert_eq!(cutoff(&c, "@local/pkg", 123).unwrap(), None);
    }
    #[test]
    fn scoped_packument() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let registry = format!("http://{}/api/", server.local_addr().unwrap());
        let tmp = tempfile::tempdir().unwrap();
        let mut env = BTreeMap::from([
            ("PREFIX".into(), tmp.path().display().to_string()),
            ("HOME".into(), tmp.path().display().to_string()),
            ("npm_config_@org:registry".into(), registry),
            ("npm_config_before".into(), "2018-01-02".into()),
        ]);
        let worker = std::thread::spawn(move || {
            let (mut sock, _) = server.accept().unwrap();
            let mut buffer = [0; 4096];
            let mut read = 0;
            while !buffer[..read].ends_with(b"\r\n\r\n") {
                let n = sock.read(&mut buffer[read..]).unwrap();
                assert_ne!(n, 0);
                read += n;
            }
            assert!(buffer[..read].starts_with(b"GET /api/@org%2fpkg "));
            let body=json!({"name":"@org/pkg","dist-tags":{"latest":"1.1.0"},"versions":{
              "1.0.0":{"name":"@org/pkg","version":"1.0.0","dist":{"tarball":"https://registry.example/pkg.tgz","shasum":"a9993e364706816aba3e25717850c26c9cd0d89d"}},
              "1.1.0":{"name":"@org/pkg","version":"1.1.0"}},"time":{"1.0.0":"2018-01-01","1.1.0":"2018-01-03"}}).to_string();
            write!(sock,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        });
        let load = |e: &BTreeMap<String, String>| {
            Config::load_from(tmp.path(), e, &BTreeMap::new(), None).unwrap()
        };
        let selected = manifest(&load(&env), "@org/pkg", "^1").unwrap();
        worker.join().unwrap();
        assert_eq!(selected["version"], "1.0.0");
        assert_eq!(selected["resolved"], "https://registry.example/pkg.tgz");
        assert_eq!(
            selected["integrity"],
            modpkg_ssri::from_data(b"abc", "sha1").unwrap().to_string()
        );
        env.insert("npm_config_offline".into(), "true".into());
        assert_eq!(manifest(&load(&env), "@org/pkg", "^1").unwrap(), selected);
        assert_eq!(
            manifest(&load(&env), "local-name", "npm:@org/pkg@^1").unwrap(),
            selected
        );
        assert!(
            manifest(&load(&env), "local-name", "npm:@org/pkg@^2")
                .unwrap_err()
                .starts_with("ETARGET")
        );
        assert!(
            manifest(&load(&env), "@org/missing", "^1")
                .unwrap_err()
                .starts_with("ENOTCACHED")
        );
    }
}
