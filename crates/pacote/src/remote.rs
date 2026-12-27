//! Direct tarball URLs, adapted from pacote/lib/remote.js. The caller checks
//! that the request came from the root package before fetching a dependency.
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
    let resolved = spec
        .fetch_spec
        .as_deref()
        .filter(|_| spec.kind == Kind::Remote)
        .ok_or("EINVALIDSPEC: expected a tarball URL")?;
    allowed(config, resolved).map_err(|e| e.to_string())?;
    let data = get_remote(resolved, config).map_err(|e| e.to_string())?;
    let pkg = super::file::manifest_from_bytes(Path::new("."), &data, resolved)?;
    let sri = Integrity::parse(
        pkg["integrity"]
            .as_str()
            .ok_or("EINTEGRITY: missing remote digest")?,
    )
    .map_err(|e| e.to_string())?;
    modpkg_cacache::write(&config.cache(), &sri, &data).map_err(|e| e.to_string())?;
    Ok(pkg)
}
/// Reification always requires an integrity value, even for an offline cache hit.
pub fn tarball(config: &Config, resolved: &str, sri: &str) -> io::Result<Vec<u8>> {
    allowed(config, resolved)?;
    super::cached_tarball(sri, &config.cache(), config.offline(), || {
        get_remote(resolved, config)
    })
}

/// Only attach registry credentials to tarballs within the selected registry
/// path. Other origins or paths need an explicit anonymous remote opt-in.
pub fn registry_tarball(
    config: &Config,
    registry: &str,
    resolved: &str,
    sri: &str,
) -> io::Result<Vec<u8>> {
    let denied = || {
        Error::new(
            ErrorKind::PermissionDenied,
            "EALLOWREMOTE: tarball outside selected registry",
        )
    };
    if modpkg_npm_registry_fetch::in_registry(registry, resolved) {
        super::tarball_with_config(resolved, sri, config)
    } else if config.get("allow-remote") == Some("all") {
        tarball(config, resolved, sri)
    } else {
        Err(denied())
    }
}

/// A version-only lock reaches RemoteFetcher via manifest resolution.
/// npm cannot take its early by-digest shortcut without an upfront pin.
pub fn version_tarball(config: &Config, url: &str, sri: &str) -> io::Result<Vec<u8>> {
    use modpkg_cacache::entry_index::{HTTP_KEY, find, read_entry, record};
    use modpkg_npm_registry_fetch::{
        get_with_cacheability, metadata::public_record, public_metadata,
    };

    let cache = config.cache();
    let integrity = Integrity::parse(sri)?;
    if (config.offline() || config.prefer_offline())
        && public_metadata(url, config)?
        && let Some(item) = find(&cache, &format!("{HTTP_KEY}{url}"))?
            .filter(|item| public_record(&item["metadata"], url))
    {
        match read_entry(&cache, &item) {
            Ok(data) if integrity.check_data(&data).is_ok() => return Ok(data),
            Ok(_) if config.offline() => {
                return Err(Error::new(ErrorKind::InvalidData, "EINTEGRITY"));
            }
            Err(error) if config.offline() => return Err(error),
            _ => {}
        }
    }
    if config.offline() {
        return Err(Error::new(ErrorKind::NotFound, "ENOTCACHED"));
    }
    // Online cache preference can reuse verified bytes across a redirect.
    // This is deliberately after the strict offline URL lookup.
    if config.prefer_offline()
        && public_metadata(url, config)?
        && let Ok(bytes) = modpkg_cacache::read(&cache, &integrity)
    {
        return Ok(bytes);
    }
    let (bytes, cacheable) = get_with_cacheability(url, config)?;
    if cacheable {
        modpkg_cacache::write(&cache, &integrity, &bytes)?;
        record(&cache, url, &integrity, bytes.len())?;
    } else {
        integrity.check_data(&bytes)?;
    }
    Ok(bytes)
}

use url::{Position, Url};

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
    let prefix = match_url
        .as_ref()
        .map_or("", |u| u.path().trim_end_matches('/'));
    if replace == "never" || !host_matches || !contains(source.path(), prefix) {
        return Some(raw.into());
    }
    let base = target.path().trim_end_matches('/');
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
    if !bytes.starts_with(&[0x1f, 0x8b]) && bytes.get(257..262) != Some(b"ustar") {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "TAR_BAD_ARCHIVE: Unrecognized archive format",
        ));
    }
    let digest = match expected {
        Some(pin) => pin,
        None => Integrity::parse(&modpkg_ssri::from_data(&bytes, "sha512")?.to_string())?,
    };
    super::extract(&bytes, dest)?;
    Ok(digest)
}
