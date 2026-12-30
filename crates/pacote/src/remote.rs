//! Direct tarball URLs, adapted from pacote/lib/remote.js. The caller checks
//! that the request came from the root package before fetching a dependency.
use modpkg_cacache::VerifiedContent;
use modpkg_config::Config;
use modpkg_npm_package_arg::{Kind, PackageSpec};
use modpkg_npm_registry_fetch::{get_remote, validate_remote_url};
use modpkg_ssri::Integrity;
use serde_json::Value;
use std::{
    io::{self, Error, ErrorKind},
    path::Path,
};

fn allowed(config: &Config, resolved: &str) -> io::Result<()> {
    if !matches!(config.get("allow-remote"), Some("root" | "all")) {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "EALLOWREMOTE: direct URL dependencies require --allow-remote=root",
        ));
    }
    validate_remote_url(resolved)
}
pub fn matches_origin(spec: &PackageSpec, resolved: &str) -> bool {
    spec.kind == Kind::Remote
        && spec.fetch_spec.as_deref() == Some(resolved)
        && validate_remote_url(resolved).is_ok()
}
/// Resolve the first download from an explicit root URL. Compute the lock SRI
/// from the actual archive, ignoring any integrity declared inside it.
pub fn manifest(config: &Config, spec: &PackageSpec) -> Result<Value, String> {
    manifest_with_pin(config, spec, None, &[])
}

fn manifest_with_pin(
    config: &Config,
    spec: &PackageSpec,
    pin: Option<&str>,
    headers: &[(&str, &str)],
) -> Result<Value, String> {
    let resolved = spec
        .fetch_spec
        .as_deref()
        .filter(|_| spec.kind == Kind::Remote)
        .ok_or("EINVALIDSPEC: expected a tarball URL")?;
    if let Some(pin) = pin {
        // The same source policy applies before a cache hit or a network
        // request. Read the manifest only from verified archive bytes.
        allowed(config, resolved).map_err(|e| e.to_string())?;
        let content =
            verified_download(config, resolved, pin, true, headers).map_err(|e| e.to_string())?;
        // RemoteFetcher requests pickIntegrityAlgorithm() from the
        // transport. Report the actual verified content address, which
        // also lets an offline fetcher locate this exact cache entry.
        let digest = content.digest().to_string();
        let data = content.into_bytes().map_err(|e| e.to_string())?;
        let mut doc = super::file::manifest_from_bytes(Path::new("."), &data, resolved)?;
        doc["integrity"] = digest.into();
        return Ok(doc);
    }
    fetch_unpinned(config, resolved, headers).map(|(pkg, _, _)| pkg)
}

/// An explicit cache add is a root request. Record only after the package
/// was validated and stored. This listing is not a trusted resolution pin.
pub fn cache_add(config: &Config, spec: &PackageSpec) -> Result<(), String> {
    let url = spec
        .fetch_spec
        .as_deref()
        .filter(|_| spec.kind == Kind::Remote)
        .ok_or("EINVALIDSPEC: expected a tarball URL")?;
    let (_, integrity, size) = fetch_unpinned(config, url, &[])?;
    modpkg_cacache::entry_index::record(&config.cache(), url, &integrity, size)
        .map_err(|e| e.to_string())
}

fn fetch_unpinned(
    config: &Config,
    resolved: &str,
    headers: &[(&str, &str)],
) -> Result<(Value, Integrity, usize), String> {
    allowed(config, resolved).map_err(|e| e.to_string())?;
    let data = modpkg_npm_registry_fetch::get_remote_with_headers(resolved, config, headers)
        .map_err(|e| e.to_string())?;
    let pkg = super::file::manifest_from_bytes(Path::new("."), &data, resolved)?;
    let sri = Integrity::parse(
        pkg["integrity"]
            .as_str()
            .ok_or("EINTEGRITY: missing remote digest")?,
    )
    .map_err(|e| e.to_string())?;
    modpkg_cacache::write(&config.cache(), &sri, &data).map_err(|e| e.to_string())?;
    Ok((pkg, sri, data.len()))
}
/// An explicit, operation-scoped cache for remote packument lookups through
/// the selected registry. Never persist URL-to-digest bindings or share them
/// across registry configurations. The first lookup validates the archive,
/// and subsequent lookups recheck its content address before reading it.
pub struct RegistryMirror<'a> {
    config: &'a Config,
    digests: std::collections::HashMap<String, String>,
}

impl<'a> RegistryMirror<'a> {
    pub fn new(config: &'a Config) -> Self {
        Self {
            config,
            digests: Default::default(),
        }
    }

    pub fn packument(
        &mut self,
        spec: &PackageSpec,
        tag: &str,
        headers: &[(&str, &str)],
    ) -> Result<Value, String> {
        let mut fetcher = RemoteFetcher::new(self.config, spec)
            .mirrored()?
            .with_headers(headers);
        let key = fetcher.mirror.clone().ok_or("Missing mirror URL")?;
        if let Some(pin) = self.digests.get(&key) {
            fetcher = fetcher.with_integrity(pin);
        }
        let result = fetcher.packument(tag)?;
        let digest = fetcher.manifest()?["_integrity"]
            .as_str()
            .ok_or("Missing archive digest")?;
        self.digests.insert(key, digest.to_owned());
        Ok(result)
    }
}

/// A direct tarball has no registry packument. Build metadata from its
/// validated package.json and bind it to a single request, never to a
/// persistent URL without an independent pin.
pub struct RemoteFetcher<'a> {
    config: &'a Config,
    spec: &'a PackageSpec,
    metadata: Option<Value>,
    pin: Option<String>,
    mirror: Option<String>,
    headers: &'a [(&'a str, &'a str)],
}

impl<'a> RemoteFetcher<'a> {
    pub fn new(config: &'a Config, spec: &'a PackageSpec) -> Self {
        Self {
            config,
            spec,
            metadata: None,
            pin: None,
            mirror: None,
            headers: &[],
        }
    }

    /// Attach public diagnostics only to this direct request. The transport
    /// validates fields against an allowlist and requires the caller to set
    /// a registry matching the target's origin and path explicitly.
    pub fn with_headers(mut self, headers: &'a [(&'a str, &'a str)]) -> Self {
        self.metadata = None;
        self.headers = headers;
        self
    }

    /// Reuse the content-addressed archive across fetchers when the caller
    /// has an independent digest, e.g. a package-lock entry.
    pub fn with_integrity(mut self, pin: &str) -> Self {
        self.metadata = None;
        self.pin = Some(pin.to_owned());
        self
    }

    /// Fetch a pinned public npm tarball through a caller-selected registry.
    /// This is an explicit operation: ordinary direct URLs never change
    /// origin, and no .npmrc or inherited environment can select the mirror.
    pub fn with_registry_mirror(self, pin: &str) -> Result<Self, String> {
        Integrity::parse(pin).map_err(|e| e.to_string())?;
        Ok(self.mirrored()?.with_integrity(pin))
    }

    fn mirrored(mut self) -> Result<Self, String> {
        let denied = "EALLOWREMOTE: expected a pinned npm tarball and explicit registry";
        let config = self.config;
        let original = self.spec.fetch_spec.as_deref().ok_or(denied)?;
        if self.spec.kind != Kind::Remote
            || !modpkg_npm_registry_fetch::in_registry("https://registry.npmjs.org/", original)
            || config.source("registry") != Some(modpkg_config::Source::Cli)
            || config.interpolated("registry")
        {
            return Err(denied.into());
        }
        allowed(config, original).map_err(|e| e.to_string())?;
        let registry = config.get("registry").ok_or(denied)?;
        let mode = config.get("replace-registry-host").unwrap_or("npmjs");
        let target = registry_resolved(original, registry, mode).ok_or(denied)?;
        if !modpkg_npm_registry_fetch::in_registry(registry, &target) {
            return Err(denied.into());
        }
        allowed(config, &target).map_err(|e| e.to_string())?;
        self.mirror = Some(target);
        Ok(self)
    }

    pub fn manifest(&mut self) -> Result<&Value, String> {
        if self.metadata.is_none() {
            let mirrored = self.mirror.as_ref().map(|target| {
                let mut request = self.spec.clone();
                request.fetch_spec = Some(target.clone());
                request
            });
            let mut doc = manifest_with_pin(
                self.config,
                mirrored.as_ref().unwrap_or(self.spec),
                self.pin.as_deref(),
                self.headers,
            )?;
            doc["_id"] = format!(
                "{}@{}",
                doc["name"].as_str().unwrap(),
                doc["version"].as_str().unwrap()
            )
            .into();
            doc["_integrity"] = doc["integrity"].take();
            doc["_resolved"] = doc["resolved"].take();
            doc["_from"] = self.spec.raw_spec.clone().into();
            let fields = doc.as_object_mut().unwrap();
            for key in [
                "resolved",
                "integrity",
                "_signatures",
                "_attestations",
                "dist",
            ] {
                fields.shift_remove(key);
            }
            self.metadata = Some(doc);
        }
        Ok(self.metadata.as_ref().unwrap())
    }

    pub fn packument(&mut self, tag: &str) -> Result<Value, String> {
        // npm/pacote lib/remote.js delegates to FileFetcher. Only the
        // simulated dist.tarball uses file:, leaving _resolved untouched.
        super::file::packument(self.manifest()?, tag)
    }
}

/// Reification always requires an integrity value, even for an offline cache hit.
pub fn tarball(config: &Config, resolved: &str, sri: &str) -> io::Result<Vec<u8>> {
    verified_remote(config, resolved, sri)?.into_bytes()
}

/// Only attach registry credentials to tarballs within the selected registry
/// path. Other origins or paths need an explicit anonymous remote opt-in.
pub fn registry_tarball(
    config: &Config,
    registry: &str,
    resolved: &str,
    sri: &str,
) -> io::Result<Vec<u8>> {
    verified_origin(config, registry, resolved, sri)?.into_bytes()
}

/// A version-only lock reaches RemoteFetcher via manifest resolution.
/// npm cannot take its early by-digest shortcut without an upfront pin.
pub fn version_tarball(config: &Config, url: &str, sri: &str) -> io::Result<Vec<u8>> {
    verified_version(config, url, sri)?.into_bytes()
}

pub fn verified_version(config: &Config, url: &str, sri: &str) -> io::Result<VerifiedContent> {
    use modpkg_cacache::entry_index::{HTTP_KEY, find, record};
    use modpkg_npm_registry_fetch::{metadata::public_record, public_metadata};

    let cache = config.cache();
    let integrity = Integrity::parse(sri)?;
    if (config.offline() || config.prefer_offline())
        && public_metadata(url, config)?
        && let Some(item) = find(&cache, &format!("{HTTP_KEY}{url}"))?
            .filter(|item| public_record(&item["metadata"], url))
    {
        let cached = (|| {
            let key = Integrity::parse(item["integrity"].as_str().unwrap_or_default())?;
            let mut entry = modpkg_cacache::read_verified(&cache, &key)?;
            if item["size"]
                .as_u64()
                .is_some_and(|size| size != entry.size())
            {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "EBADSIZE: cache entry size mismatch",
                ));
            }
            entry.check_pin(&integrity)?;
            Ok(entry)
        })();
        if cached.is_ok() || config.offline() {
            return cached;
        }
    }
    if config.offline() {
        return Err(Error::new(ErrorKind::NotFound, "ENOTCACHED"));
    }
    // Online cache preference can reuse verified bytes across a redirect.
    // This is deliberately after the strict offline URL lookup.
    if config.prefer_offline()
        && public_metadata(url, config)?
        && let Ok(bytes) = modpkg_cacache::read_verified(&cache, &integrity)
    {
        return Ok(bytes);
    }
    let (mut archive, cacheable) =
        modpkg_npm_registry_fetch::get_verified_archive(url, config, false, &integrity)?;
    if cacheable && public_metadata(url, config)? {
        archive.publish(&cache)?;
        record(&cache, url, &integrity, archive.size() as usize)?;
    }
    Ok(archive)
}

use url::{Position, Url};

// Arborist removes one trailing slash. Additional empty path components
// belong to the configured registry or to its replacement selector.
fn registry_path(url: &Url) -> &str {
    url.path().strip_suffix('/').unwrap_or(url.path())
}

fn contains(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|tail| tail.starts_with('/'))
}
fn parse(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    (matches!(url.scheme(), "https" | "http")
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && !raw.contains('\\')
        && !raw.chars().any(char::is_control))
    .then_some(url)
}

/// Rewrite only the fetch target. The stored lockfile keeps its original URL.
pub fn registry_resolved(raw: &str, registry: &str, replace: &str) -> Option<String> {
    if raw.starts_with("file:") || raw.starts_with("git+") {
        return Some(raw.into());
    }
    let source = parse(raw)?;
    let mut target = parse(registry)?;
    let replace = match replace {
        "" | "npmjs" => "registry.npmjs.org",
        value => value,
    };
    let match_url = if replace.contains("://") {
        Some(parse(replace)?)
    } else {
        None
    };
    let host_matches = if let Some(url) = &match_url {
        url[Position::BeforeHost..Position::AfterPort]
            == source[Position::BeforeHost..Position::AfterPort]
    } else {
        replace == "always" || source.host_str() == Some(replace)
    };
    let prefix = match_url.as_ref().map_or("", registry_path);
    if replace == "never" || !host_matches || !contains(source.path(), prefix) {
        return Some(raw.into());
    }
    let base = registry_path(&target);
    let path = if !prefix.is_empty() {
        format!("{base}{}", &source.path()[prefix.len()..])
    } else if !base.is_empty() && !contains(source.path(), base) {
        format!("{base}{}", source.path())
    } else {
        source.path().into()
    };
    target.set_path(&path);
    Some(target.into())
}

/// Apply registry host replacement only to registry tarballs. Direct remote
/// dependencies retain their caller-approved origin.
pub fn registry_archive(
    config: &Config,
    registry: &str,
    resolved: &str,
    sri: &str,
) -> io::Result<Vec<u8>> {
    registry_download(config, registry, resolved, sri).map(|(_, bytes)| bytes)
}

/// Return the actual URL for the registry cache index. Lockfiles retain
/// their original URL even when a configured mirror serves the tarball.
pub fn registry_download(
    config: &Config,
    registry: &str,
    resolved: &str,
    sri: &str,
) -> io::Result<(String, Vec<u8>)> {
    let mode = config.get("replace-registry-host").unwrap_or("npmjs");
    let url = registry_resolved(resolved, registry, mode)
        .ok_or_else(|| Error::other("ERESOLVED: invalid tarball URL"))?;
    let bytes = registry_tarball(config, registry, &url, sri)?;
    Ok((url, bytes))
}

#[derive(Debug)]
pub struct IntegrityError {
    pub expected: Integrity,
}

impl std::fmt::Display for IntegrityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EINTEGRITY: remote tarball digest mismatch")
    }
}
impl std::error::Error for IntegrityError {}

/// First downloads may compute a digest only for explicitly permitted URLs.
/// Lockfile consumers always use the pinned tarball path.
pub fn extract(
    config: &Config,
    resolved: &str,
    sri: Option<&str>,
    dest: &Path,
) -> io::Result<Integrity> {
    extract_with_git_ignore(config, resolved, sri, dest, false)
}

/// Apply pacote's allowGitIgnore option only at extraction time.
pub fn extract_with_git_ignore(
    config: &Config,
    resolved: &str,
    sri: Option<&str>,
    dest: &Path,
    allow_git_ignore: bool,
) -> io::Result<Integrity> {
    allowed(config, resolved)?;
    let expected = sri.map(Integrity::parse).transpose()?;
    let bytes = match sri {
        Some(sri) => tarball(config, resolved, sri),
        None => get_remote(resolved, config),
    }
    .map_err(|mut error| {
        if let Some(http) = error
            .get_mut()
            .and_then(|e| e.downcast_mut::<modpkg_npm_registry_fetch::errors::HttpError>())
        {
            http.package = Some(resolved.to_string());
        } else if error.kind() == ErrorKind::TimedOut {
            return Error::new(
                ErrorKind::TimedOut,
                "ERR_SOCKET_TIMEOUT: tarball fetch timeout",
            );
        } else if let Some(pin) = &expected
            && error.to_string().starts_with("EINTEGRITY")
        {
            return Error::new(
                ErrorKind::InvalidData,
                IntegrityError {
                    expected: pin.clone(),
                },
            );
        }
        error
    })?;
    if !bytes.starts_with(&[0x1f, 0x8b]) && !super::plain_tar(&bytes, false) {
        return Err(Error::new(
            ErrorKind::InvalidData,
            super::TarFailure::Unrecognized.diagnostic(),
        ));
    }
    let digest = match expected {
        Some(pin) => pin,
        None => Integrity::parse(&modpkg_ssri::from_data(&bytes, "sha512")?.to_string())?,
    };
    // The parser may reject decoded bytes even after a valid gzip header.
    // Preserve zlib and filesystem errors without inspecting their text.
    let mode = super::ArchiveMode::extraction(allow_git_ignore);
    super::extract_with_mode(&bytes, dest, mode).map_err(|error| {
        if let Some(failure) = error
            .get_ref()
            .and_then(|e| e.downcast_ref::<super::TarFailure>())
        {
            Error::new(error.kind(), failure.diagnostic())
        } else {
            error
        }
    })?;
    Ok(digest)
}

/// Resolve an explicitly authorized, integrity-pinned remote dependency.
pub fn verified_remote(config: &Config, url: &str, sri: &str) -> io::Result<VerifiedContent> {
    allowed(config, url)?;
    verified_download(config, url, sri, true, &[])
}

/// Apply the same host and origin checks as registry_download before any
/// cache lookup. A cache hit may never bypass source policy.
pub fn verified_registry(
    config: &Config,
    registry: &str,
    resolved: &str,
    sri: &str,
) -> io::Result<VerifiedContent> {
    let mode = config.get("replace-registry-host").unwrap_or("npmjs");
    let url = registry_resolved(resolved, registry, mode)
        .ok_or_else(|| Error::other("ERESOLVED: invalid tarball URL"))?;
    verified_origin(config, registry, &url, sri)
}
fn verified_origin(
    config: &Config,
    registry: &str,
    url: &str,
    sri: &str,
) -> io::Result<VerifiedContent> {
    if modpkg_npm_registry_fetch::in_registry(registry, url) {
        verified_download(config, url, sri, false, &[])
    } else if config.get("allow-remote") == Some("all") {
        verified_remote(config, url, sri)
    } else {
        Err(Error::new(
            ErrorKind::PermissionDenied,
            "EALLOWREMOTE: tarball outside selected registry",
        ))
    }
}

fn verified_download(
    config: &Config,
    url: &str,
    sri: &str,
    remote: bool,
    headers: &[(&str, &str)],
) -> io::Result<VerifiedContent> {
    let key = Integrity::parse(sri)?;
    let cache = config.cache();
    let cached = || match modpkg_cacache::read_verified_archive(&cache, &key) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == ErrorKind::NotFound && config.offline() => {
            Err(Error::new(ErrorKind::NotFound, "ENOTCACHED"))
        }
        Err(e)
            if !config.offline()
                && matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    };
    if let Some(data) = cached()? {
        return Ok(data);
    }
    let flight = super::inflight::Download::new(&cache, &key);
    let _guard = flight.lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(data) = cached()? {
        return Ok(data);
    }
    let (mut data, _) = modpkg_npm_registry_fetch::get_verified_archive_with_headers(
        url, config, remote, &key, headers,
    )?;
    // Only the verified content address is stored, never the URL or headers.
    data.publish(&cache)?;
    Ok(data)
}
