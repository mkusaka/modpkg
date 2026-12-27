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
