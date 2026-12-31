//! Public registry JSON replay for pacote and libnpmsearch. Reuse verified
//! npm cache records while keeping mod's own pointer files separate.
mod npm;
use super::{Config, Url};
use modpkg_ssri::Integrity;
use npm::Seed;
pub(super) use npm::{COMPACT_ACCEPT, FULL_JSON};
use serde_json::Value;
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use ureq::http::HeaderMap;

const FRESH_UNTIL: &str = "?mod-fresh-until=";
const ETAG: &str = "?mod-etag=";
const DAY: u64 = 24 * 60 * 60;
fn now() -> Option<u64> {
    Some(SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs())
}

pub(super) struct CachePolicy {
    pub cacheable: bool,
    npm: Option<Seed>,
    expires: Option<u64>,
    pub(super) unchanged: bool,
    validator: Option<String>,
}
impl CachePolicy {
    pub(super) fn consider_npm(&mut self, headers: &HeaderMap) {
        if self.cacheable && self.expires.is_some() {
            self.npm = Seed::from_headers(headers);
        }
    }

    pub(super) fn consider_compact(&mut self, headers: &HeaderMap) {
        if self.cacheable && self.expires.is_some() {
            self.npm = Seed::from_compact_headers(headers);
        }
    }

    pub(super) fn new(cacheable: bool, headers: &HeaderMap) -> Self {
        Self {
            cacheable,
            npm: None,
            expires: if cacheable { expires(headers) } else { None },
            unchanged: false,
            validator: if cacheable && known_variants(headers) {
                let mut tags = headers.get_all("etag").iter();
                let tag = tags
                    .next()
                    .and_then(|v| v.to_str().ok())
                    .and_then(entity_tag);
                tag.filter(|_| tags.next().is_none()).map(str::to_owned)
            } else {
                None
            },
        }
    }
}

// Bound freshness by the response's apparent age. A clock ahead of the
// client cannot move the freshness window into the future. Keep units in
// milliseconds so npm can use the same timestamp without rounding up.
fn response_time(headers: &HeaderMap, received: u64) -> Option<u64> {
    let mut dates = headers.get_all("date").iter();
    let Some(date) = dates.next() else {
        return Some(received);
    };
    let raw = date.to_str().ok()?;
    if dates.next().is_some() || !raw.ends_with(" GMT") {
        return None;
    }
    let millis = modpkg_config::typed_field::timestamp(raw)?;
    Some(received.min(u64::try_from(millis).ok()?))
}

// Only explicit max-age makes a public response reusable online. Ignore
// unknown Vary combinations and ambiguous or repeated freshness directives.
fn expires(headers: &HeaderMap) -> Option<u64> {
    expires_at(headers, now()?)
}

fn expires_at(headers: &HeaderMap, received: u64) -> Option<u64> {
    let mut lifetime = None;
    for header in headers.get_all("cache-control") {
        let text = header.to_str().ok()?;
        if text.contains('"') {
            return None;
        }
        for part in text.split(',') {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            if key.trim().eq_ignore_ascii_case("no-cache") {
                return None;
            }
            if key.trim().eq_ignore_ascii_case("max-age") {
                let value = value.trim();
                if lifetime.is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                lifetime = Some(value.parse::<u64>().ok()?);
            }
        }
    }
    let lifetime = lifetime?;
    if !known_variants(headers) {
        return None;
    }
    let mut ages = headers.get_all("age").iter();
    let age: u64 = match ages.next() {
        None => 0,
        Some(value) if ages.next().is_none() => value.to_str().ok()?.trim().parse().ok()?,
        _ => return None,
    };
    let origin = response_time(headers, received.checked_mul(1000)?)? / 1000;
    let age = age.max(received.checked_sub(origin)?);
    let seconds = lifetime.checked_sub(age)?.min(DAY);
    if seconds == 0 {
        return None;
    }
    received.checked_add(seconds)
}

fn known_variants(headers: &HeaderMap) -> bool {
    headers.get_all("vary").iter().all(|header| {
        header.to_str().is_ok_and(|s| {
            s.split(',').all(|name| {
                ["accept", "accept-encoding"]
                    .iter()
                    .any(|k| name.trim().eq_ignore_ascii_case(k))
            })
        })
    })
}

// Accept a single bounded, quoted validator. Validate again at the disk
// boundary. Never turn a wildcard, list or untrusted line into a header.
fn entity_tag(raw: &str) -> Option<&str> {
    let token = raw.strip_prefix("W/").unwrap_or(raw);
    let opaque = token.strip_prefix('"')?.strip_suffix('"')?;
    (raw.len() <= 256
        && opaque
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-/+".contains(&b)))
    .then_some(raw)
}

fn fresh_document(marker: &str, c: &Config) -> Option<Value> {
    let (digest, expiry) = marker.split_once(FRESH_UNTIL)?;
    let remaining = expiry.parse::<u64>().ok()?.checked_sub(now()?)?;
    if remaining == 0 || remaining > DAY {
        return None;
    }
    let sri = Integrity::parse(digest).ok()?;
    let bytes = modpkg_cacache::read(&c.cache(), &sri).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn header_allowed(name: &str, value: &str) -> bool {
    let excluded: &[&str] = match name.to_ascii_lowercase().as_str() {
        "set-cookie" | "authorization" | "cookie" | "proxy-authorization" | "npm-otp" => {
            return false;
        }
        "cache-control" => &["no-store", "private"],
        "vary" => &["*", "authorization", "cookie", "npm-otp"],
        _ => return true,
    };
    value.split(',').all(|item| {
        let key = item.split('=').next().unwrap_or_default().trim();
        !excluded.iter().any(|name| key.eq_ignore_ascii_case(name))
    })
}
pub(super) fn cacheable(headers: &ureq::http::HeaderMap) -> bool {
    headers.iter().all(|(key, value)| {
        value
            .to_str()
            .is_ok_and(|s| header_allowed(key.as_str(), s))
    })
}
pub fn public_record(metadata: &Value, url: &str) -> bool {
    metadata["url"] == url
        && metadata["status"].as_u64().unwrap_or(200) == 200
        && ["reqHeaders", "resHeaders"]
            .iter()
            .all(|field| match metadata.get(field) {
                None => true,
                Some(Value::Object(headers)) => headers.iter().all(|(key, value)| match value {
                    Value::Array(list) => list
                        .iter()
                        .all(|v| v.as_str().is_some_and(|s| header_allowed(key, s))),
                    Value::String(s) => header_allowed(key, s),
                    _ => false,
                }),
                _ => false,
            })
}
/// URL keys point to cacache integrity objects, never credential-bearing URLs.
/// This index is private to mod and does not overwrite npm's index-v5.
fn index_path(url: &str, c: &Config) -> std::io::Result<std::path::PathBuf> {
    let key = modpkg_ssri::from_data(url.as_bytes(), "sha256")?.hex_digest();
    Ok(c.cache().join("mod-packuments-v1").join(key))
}
/// An optional install may omit a never-cached public packument, not one
/// with unavailable, corrupt or private evidence. Never reinterpret a missing
/// content blob as a missing index record.
pub fn uncached_public_packument(url: &str, c: &Config) -> bool {
    use std::io::ErrorKind;
    if !c.offline() || !super::public_metadata(url, c).unwrap_or(false) {
        return false;
    }
    let Ok(pointer) = index_path(url, c) else {
        return false;
    };
    let cache = c.cache();
    let absent_or_dir = |path: &Path| match path.symlink_metadata() {
        Ok(info) => info.is_dir(),
        Err(err) => err.kind() == ErrorKind::NotFound,
    };
    absent_or_dir(&cache)
        && pointer.parent().is_some_and(absent_or_dir)
        && pointer
            .symlink_metadata()
            .is_err_and(|err| err.kind() == ErrorKind::NotFound)
        && modpkg_cacache::entry_index::no_http_record(&cache, url)
}

fn read_packument(path: &Path, url: &str, c: &Config) -> std::io::Result<Value> {
    use std::io::ErrorKind;
    let cache = c.cache();
    // npm can retain a different public response for the URL in index-v5
    // while pruning content referenced only by mod-packuments-v1.
    let bytes = match std::fs::read_to_string(path)
        .and_then(|hash| modpkg_cacache::read(&cache, &Integrity::parse(&hash)?))
    {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            modpkg_cacache::entry_index::read_http(&cache, url, |meta| {
                // An invalidated private pointer must not be resurrected
                // by the create-only npm copy of our own response.
                !matches!(
                    meta["modpkg"].as_str(),
                    Some("full-json-v1" | "compact-json-v1")
                ) && public_record(meta, url)
            })?
        }
        Err(e) => return Err(e),
    };
    Ok(serde_json::from_slice(&bytes)?)
}
#[cfg(test)]
fn fresh_packument(path: &Path, c: &Config) -> Option<Value> {
    fresh_document(&std::fs::read_to_string(path).ok()?, c)
}

fn cache_packument(
    path: &Path,
    bytes: &[u8],
    c: &Config,
    expires: Option<u64>,
    tag: Option<&str>,
) -> std::io::Result<Integrity> {
    let digest = modpkg_ssri::from_data(bytes, "sha512")?.to_string();
    let key = Integrity::parse(&digest)?;
    modpkg_cacache::write(&c.cache(), &key, bytes)?;
    write_pointer(path, &digest, expires, tag)?;
    Ok(key)
}

fn write_pointer(
    path: &Path,
    digest: &str,
    expires: Option<u64>,
    tag: Option<&str>,
) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(digest.as_bytes())?;
    if let Some(tag) = tag {
        write!(tmp, "{ETAG}{tag}")?;
    }
    // SRI options are ignored by older readers. Keep freshness and the
    // corresponding digest together across atomic pointer replacement.
    if let Some(until) = expires {
        write!(tmp, "{FRESH_UNTIL}{until}")?;
    }
    tmp.persist(path)?;
    Ok(())
}
/// Make an explicitly requested public package visible to cache listing.
pub fn index_packument(url: &str, c: &Config) -> std::io::Result<()> {
    if !super::public_metadata(url, c)? {
        return Ok(());
    }
    let path = index_path(url, c)?;
    if !path.is_file() {
        return Ok(());
    }
    let key = Integrity::parse(&std::fs::read_to_string(path)?)?;
    if let Some((_, size)) = modpkg_cacache::has_content(&c.cache(), &key)? {
        modpkg_cacache::entry_index::record(&c.cache(), url, &key, size as usize)?;
    }
    Ok(())
}
// Search also uses the JSON cache. Advertise package identity only for
// canonical package endpoints on the configured (possibly scoped) registry.
pub(super) fn package_name(url: &url::Url, c: &Config) -> Option<String> {
    let segment = url.path_segments()?.next_back()?;
    let name = segment.replace("%2f", "/").replace("%2F", "/");
    let endpoint = super::endpoint(c.registry_for(&name), &name.replace('/', "%2f")).ok()?;
    (npm::valid_name(&name) && endpoint == *url).then_some(name)
}

/// Request a specific metadata representation for an in-memory fetcher.
/// Abbreviated responses must never enter the full-document disk index.
pub fn request_packument(url: &str, c: &Config, full: bool) -> std::io::Result<(Value, bool)> {
    let options = super::GetOptions {
        install_metadata: !full,
        ..Default::default()
    };
    let (bytes, policy) = super::request_with_headers(
        url,
        c,
        false,
        None,
        &options,
        super::ExtraHeaders::Json(None),
        super::buffered,
    )?;
    let pack = serde_json::from_slice(&bytes).map_err(|e| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, format!("EJSONPARSE: {e}"))
    })?;
    Ok((pack, policy.cacheable))
}

pub fn packument(url: &str, c: &Config) -> Result<Value, String> {
    let shared = super::public_metadata(url, c).map_err(|e| e.to_string())?;
    fetch(url, c, shared, false, Document::Packument)
}
/// Commands such as view and outdated request the current version listing
/// even within max-age. An explicit offline preference still takes priority.
pub fn latest_packument(url: &str, c: &Config) -> Result<Value, String> {
    let shared = super::public_metadata(url, c).map_err(|e| e.to_string())?;
    fetch(url, c, shared, true, Document::Packument)
}
/// Only cache the fixed libnpmsearch query. The cache pointer contains a
/// digest, never the raw search text or a credential-bearing URL.
pub fn search(url: &Url, c: &Config) -> Result<Value, String> {
    let base = super::endpoint(c.get("registry").ok_or("Invalid registry")?, "-/v1/search")?;
    if !url.username().is_empty()
        || url.password().is_some()
        || base.origin() != url.origin()
        || base.path() != url.path()
        || url.fragment().is_some()
        || !url.query_pairs().all(|(k, _)| {
            matches!(
                k.as_ref(),
                "text" | "size" | "from" | "quality" | "popularity" | "maintenance"
            )
        })
    {
        return Err("Invalid registry search URL".into());
    }
    let shared = super::public_metadata(base.as_str(), c).map_err(|e| e.to_string())?;
    fetch(url.as_str(), c, shared, false, Document::Search)
}
type CompactSelector<'a> = dyn Fn(&Value) -> Result<(), String> + 'a;

#[derive(Clone, Copy)]
enum Document<'a> {
    Packument,
    Exec(&'a CompactSelector<'a>),
    Search,
}

/// A cold, explicitly requested exec package is resolved against the compact
/// representation first. Selection, not speculative cache warming, drives
/// the request. Ordinary fetchers continue to request only their own format.
pub fn exec_packument(
    url: &str,
    c: &Config,
    select: &CompactSelector<'_>,
) -> Result<Value, String> {
    let shared = super::public_metadata(url, c).map_err(|e| e.to_string())?;
    fetch(url, c, shared, false, Document::Exec(select))
}

fn missing(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

fn compact_preflight(
    url: &str,
    c: &Config,
    select: &CompactSelector<'_>,
) -> Result<Option<npm::Compact>, String> {
    let options = super::GetOptions {
        install_metadata: true,
        ..Default::default()
    };
    let response = super::request_with_headers(
        url,
        c,
        false,
        None,
        &options,
        super::ExtraHeaders::Json(None),
        super::buffered,
    );
    let (bytes, policy) = match response {
        Ok(r) => r,
        // pacote falls back to full metadata when a registry lacks corgi.
        Err(e)
            if e.get_ref()
                .and_then(|e| e.downcast_ref::<super::errors::HttpError>())
                .is_some_and(|e| e.status.as_u16() == 404) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e.to_string()),
    };
    let pack = serde_json::from_slice(&bytes).map_err(|e| format!("EJSONPARSE: {e}"))?;
    select(&pack)?;
    Ok(policy
        .npm
        .filter(|_| npm::eligible(c, url, &pack))
        .map(|seed| npm::Compact { seed, bytes }))
}

fn fetch(
    url: &str,
    c: &Config,
    shared: bool,
    refresh: bool,
    document: Document<'_>,
) -> Result<Value, String> {
    let path = index_path(url, c).map_err(|e| e.to_string())?;
    if shared && (c.offline() || c.prefer_offline()) {
        match read_packument(&path, url, c) {
            Ok(pack) => return Ok(pack),
            Err(e) if c.offline() && e.kind() != std::io::ErrorKind::NotFound => {
                return Err(e.to_string());
            }
            Err(_) => {}
        }
    }
    if c.offline() {
        return Err("ENOTCACHED: registry metadata unavailable offline".into());
    }
    let pointer = if shared && !c.prefer_offline() {
        std::fs::read_to_string(&path).ok()
    } else {
        None
    };
    if shared
        && !refresh
        && !c.prefer_offline()
        && c.get("prefer-online") != Some("true")
        && c.get("cache-max")
            .and_then(|s| s.parse::<i64>().ok())
            .is_none_or(|v| v > 0)
        && let Some(pack) = pointer.as_deref().and_then(|raw| fresh_document(raw, c))
    {
        return Ok(pack);
    }
    let compact = if let Document::Exec(select) = document
        && shared
        && missing(&path)
        && Url::parse(url).ok().is_some_and(|parsed| {
            (parsed.scheme() == "https" || parsed.host_str() == Some("127.0.0.1"))
                && package_name(&parsed, c).is_some()
        })
        && modpkg_cacache::entry_index::bucket_path(
            &c.cache(),
            &format!("{}{url}", modpkg_cacache::entry_index::HTTP_KEY),
        )
        .is_ok_and(|bucket| missing(&bucket))
    {
        compact_preflight(url, c, select)?
    } else {
        None
    };
    let cached = pointer.as_deref().and_then(|raw| {
        let (digest, options) = raw.split_once(ETAG)?;
        let tag = entity_tag(options.split('?').next()?)?;
        Some((Integrity::parse(digest).ok()?, tag))
    });
    let get = |tag| {
        let extra = match document {
            Document::Packument | Document::Exec(_) => super::ExtraHeaders::Json(tag),
            Document::Search => super::ExtraHeaders::Search(tag),
        };
        super::request_with_headers(
            url,
            c,
            false,
            None,
            &Default::default(),
            extra,
            super::buffered,
        )
        .map_err(|e| e.to_string())
    };
    let unconditional = || get(None);
    let (bytes, policy) = if let Some((key, tag)) = cached {
        let (body, policy) = get(Some(tag))?;
        if !policy.unchanged {
            (body, policy)
        } else if let Ok(bytes) = modpkg_cacache::read(&c.cache(), &key) {
            // Use the digest paired with the request, never a concurrently
            // replaced pointer. A 304 with no freshness cannot extend it.
            if std::fs::read_to_string(&path).ok() == pointer {
                if !policy.cacheable {
                    std::fs::remove_file(&path).map_err(|e| e.to_string())?;
                } else if policy.expires.is_some()
                    || pointer.as_ref().is_some_and(|s| s.contains(FRESH_UNTIL))
                {
                    write_pointer(
                        &path,
                        &key.to_string(),
                        policy.expires,
                        Some(policy.validator.as_deref().unwrap_or(tag)),
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            return serde_json::from_slice(&bytes).map_err(|e| format!("EJSONPARSE: {e}"));
        } else {
            // The response has no body. Recover a missing or corrupt blob
            // with one ordinary GET rather than replaying unverified bytes.
            unconditional()?
        }
    } else {
        unconditional()?
    };
    let pack = serde_json::from_slice(&bytes).map_err(|e| format!("EJSONPARSE: {e}"))?;
    if shared && policy.cacheable {
        let digest = cache_packument(
            &path,
            &bytes,
            c,
            policy.expires,
            policy.validator.as_deref(),
        )
        .map_err(|e| e.to_string())?;
        if let Some(seed) = policy.npm {
            // The native cache already succeeded. Never fail the install
            // because a shared npm index is unavailable or read-only.
            if compact.is_some() {
                let _ = seed.publish_variants(c, url, &pack, &digest, bytes.len(), compact);
            } else {
                let _ = seed.publish(c, url, &pack, &digest, bytes.len());
            }
        }
    } else if shared && path.is_file() {
        // A later private/no-store response must not leave a stale pointer.
        std::fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    Ok(pack)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeMap, fs};
    #[test]
    fn only_never_cached_public_records_can_be_pruned_as_optional() {
        use std::{collections::BTreeMap, fs};
        let d = tempfile::tempdir().unwrap();
        let url = "https://registry.npmjs.org/missing";
        let env = BTreeMap::from([
            (
                "npm_config_cache".into(),
                d.path().join("cache").to_string_lossy().into_owned(),
            ),
            ("npm_config_offline".into(), "true".into()),
        ]);
        let c = Config::load_from(d.path(), &env, &Default::default(), None).unwrap();
        assert!(uncached_public_packument(url, &c));
        let private = Config::load_from(
            d.path(),
            &env,
            &BTreeMap::from([(
                "//registry.npmjs.org/:_authToken".into(),
                "test-only".into(),
            )]),
            None,
        )
        .unwrap();
        assert!(!uncached_public_packument(url, &private));
        let pointer = index_path(url, &c).unwrap();
        let npm = modpkg_cacache::entry_index::bucket_path(
            &c.cache(),
            &format!("make-fetch-happen:request-cache:{url}"),
        )
        .unwrap();
        let native = c
            .cache()
            .join("mod-index-v1")
            .join(npm.strip_prefix(c.cache().join("index-v5")).unwrap());
        for path in [pointer, npm, native] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "stale or corrupt record").unwrap();
            assert!(!uncached_public_packument(url, &c));
            fs::remove_file(&path).unwrap();
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink("missing-record", &path).unwrap();
                assert!(!uncached_public_packument(url, &c));
                fs::remove_file(&path).unwrap();
            }
            assert!(uncached_public_packument(url, &c));
        }
    }

    #[test]
    fn metadata_cache_is_scoped_and_validated() {
        let d = tempfile::tempdir().unwrap();
        let env = BTreeMap::from([
            ("HOME".into(), d.path().display().to_string()),
            ("PREFIX".into(), d.path().display().to_string()),
            ("npm_config_offline".into(), "true".into()),
        ]);
        let c = Config::load_from(d.path(), &env, &BTreeMap::new(), None).unwrap();
        let url = "https://reg.example/p";
        let path = index_path(url, &c).unwrap();
        cache_packument(&path, br#"{"name":"p"}"#, &c, None, None).unwrap();
        assert_eq!(packument(url, &c).unwrap()["name"], "p");
        assert!(packument("https://other.example/p", &c).is_err());
        let private = Config::load_from(
            d.path(),
            &env,
            &BTreeMap::from([("//reg.example/:_authToken".into(), "secret".into())]),
            None,
        )
        .unwrap();
        assert!(packument(url, &private).is_err());
        fs::write(path, "corrupt").unwrap();
        assert!(packument(url, &c).unwrap_err().contains("EINTEGRITY"));
    }

    #[test]
    fn offline_npm_index_after_private_content_is_pruned() {
        use modpkg_cacache::{PutOptions, entry_index, put, remove_content};
        use serde_json::json;
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().display().to_string();
        let env = BTreeMap::from([
            ("HOME".into(), home.clone()),
            ("PREFIX".into(), home.clone()),
            ("npm_config_cache".into(), home),
            ("npm_config_offline".into(), "true".into()),
        ]);
        let c = Config::load_from(temp.path(), &env, &BTreeMap::new(), None).unwrap();
        let url = "https://registry.example/pkg";
        let path = index_path(url, &c).unwrap();
        let cache = c.cache();
        let key = format!("{}{url}", entry_index::HTTP_KEY);
        let private = br#"{"name":"pkg","dist-tags":{"latest":"1.0.0"}}"#;
        let npm = br#"{"name":"pkg","dist-tags":{"latest":"2.0.0"}}"#;
        cache_packument(&path, private, &c, None, None).unwrap();
        index_packument(url, &c).unwrap();
        let old = Integrity::parse(&fs::read_to_string(&path).unwrap()).unwrap();
        let publish = |policy| {
            let options = PutOptions {
                metadata: Some(json!({
                    "url":url, "status":200, "reqHeaders":{"accept":"application/json"},
                    "resHeaders":{"cache-control":policy}
                })),
                ..Default::default()
            };
            put(&cache, &key, npm, options).unwrap();
        };
        publish("public");
        let pointer = entry_index::bucket_path(&cache, &key).unwrap();
        let index = fs::read(&pointer).unwrap();
        assert_eq!(packument(url, &c).unwrap()["dist-tags"]["latest"], "1.0.0");

        let record = entry_index::info(&cache, &key).unwrap().unwrap();
        assert_eq!(record["integrity"], old.to_string());
        let content = Path::new(record["path"].as_str().unwrap());
        fs::write(content, b"broken").unwrap();
        assert!(packument(url, &c).unwrap_err().contains("EINTEGRITY"));

        // A dangling private pointer is not an integrity failure. Both
        // private indexes point at the same object removed by maintenance.
        assert!(remove_content(&cache, &old).unwrap());
        assert_eq!(packument(url, &c).unwrap()["dist-tags"]["latest"], "2.0.0");
        assert_eq!(fs::read(&pointer).unwrap(), index);
        fs::remove_file(&path).unwrap();
        assert_eq!(packument(url, &c).unwrap()["dist-tags"]["latest"], "2.0.0");

        // Malformed pointers remain fatal even with a usable npm response.
        fs::write(&path, "broken").unwrap();
        assert!(packument(url, &c).unwrap_err().contains("EINTEGRITY"));
        fs::remove_file(path).unwrap();
        publish("private");
        assert!(packument(url, &c).unwrap_err().contains("ENOTCACHED"));
        publish("public");
        entry_index::delete(&cache, &key, false).unwrap();
        assert!(packument(url, &c).unwrap_err().contains("ENOTCACHED"));
    }

    #[test]
    fn npm_records_exclude_private_and_credentialed_metadata() {
        use serde_json::json;
        let url = "https://mock.registry/package";
        for (field, key, value) in [
            ("reqHeaders", "Authorization", "Bearer example"),
            ("reqHeaders", "Cookie", "session=example"),
            ("resHeaders", "Cache-Control", "no-store"),
            ("resHeaders", "Vary", "accept, authorization"),
            ("resHeaders", "Set-Cookie", "session=example"),
        ] {
            let metadata = json!({"url":url,(field):{(key):value}});
            assert!(!public_record(&metadata, url));
            let metadata = json!({"url":url,(field):{(key):[value]}});
            assert!(!public_record(&metadata, url));
        }
        assert!(public_record(
            &json!({"url":url,"resHeaders":{"cache-control":["public","max-age=0"]}}),
            url
        ));
        assert!(!public_record(&json!({"url":url,"status":404}), url));
    }
    #[test]
    fn honor_private_response_headers() {
        for (key, value) in [
            ("cache-control", "private"),
            ("cache-control", "max-age=60, No-Store"),
            ("vary", "Accept, Authorization"),
            ("vary", "Cookie"),
            ("set-cookie", "session=synthetic"),
        ] {
            let mut headers = ureq::http::HeaderMap::new();
            headers.insert(key, value.parse().unwrap());
            assert!(!cacheable(&headers));
        }
        assert!(cacheable(&ureq::http::HeaderMap::new()));
    }
}

#[cfg(test)]
mod freshness {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn freshness_is_explicit_and_bounded() {
        let mut headers = HeaderMap::new();
        assert_eq!(expires(&headers), None);
        for cc in [
            "public",
            "max-age=0",
            "max-age=1,max-age=999",
            "no-cache,max-age=60",
            "max-age=-12",
            "max-age=invalid",
        ] {
            headers.insert("cache-control", cc.parse().unwrap());
            assert_eq!(expires(&headers), None, "{cc}");
        }
        headers.insert("cache-control", "max-age=60".parse().unwrap());
        headers.insert("age", "60".parse().unwrap());
        assert_eq!(expires(&headers), None);
        headers.insert("age", "10".parse().unwrap());
        let start = now().unwrap();
        assert!(expires(&headers).unwrap() >= start + 50);
        headers.insert("vary", "user-agent".parse().unwrap());
        assert_eq!(expires(&headers), None);
        headers.remove("vary");
        headers.insert("cache-control", "max-age=9999999".parse().unwrap());
        assert!(expires(&headers).unwrap() <= now().unwrap() + DAY);
    }

    #[test]
    fn freshness_accounts_for_date_and_age_without_double_counting() {
        let mut headers = HeaderMap::new();
        headers.insert("cache-control", "public, max-age=60".parse().unwrap());
        let date = "Sun, 06 Nov 1994 08:49:37 GMT";
        let origin = 784_111_777;
        let received = origin + 25;
        assert_eq!(expires_at(&headers, received), Some(received + 60));
        headers.insert("date", date.parse().unwrap());
        assert_eq!(expires_at(&headers, received), Some(origin + 60));
        assert_eq!(expires_at(&headers, origin + 60), None);
        assert_eq!(expires_at(&headers, origin - 20), Some(origin + 40));
        headers.insert("age", "15".parse().unwrap());
        assert_eq!(expires_at(&headers, received), Some(origin + 60));
        headers.insert("age", "35".parse().unwrap());
        assert_eq!(expires_at(&headers, received), Some(received + 25));
        headers.append("date", date.parse().unwrap());
        assert_eq!(expires_at(&headers, received), None);
        for invalid in ["1994-11-06", "invalid GMT", ""] {
            headers.insert("date", invalid.parse().unwrap());
            assert_eq!(expires_at(&headers, received), None);
        }
    }

    #[test]
    fn old_expired_and_corrupt_pointers_do_not_count_as_fresh() {
        let tmp = tempfile::tempdir().unwrap();
        let opts = BTreeMap::from([("cache".into(), tmp.path().display().to_string())]);
        let config = Config::load_from(tmp.path(), &BTreeMap::new(), &opts, None).unwrap();
        let url = "https://example.invalid/hello";
        let path = index_path(url, &config).unwrap();
        let data = br#"{"ok":true}"#;
        for stale in [None, Some(0), Some(u64::MAX)] {
            cache_packument(&path, data, &config, stale, None).unwrap();
            assert!(fresh_packument(&path, &config).is_none());
            assert_eq!(read_packument(&path, url, &config).unwrap()["ok"], true);
        }
        cache_packument(&path, data, &config, Some(now().unwrap() + 300), None).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            Integrity::parse(&raw).unwrap().to_string(),
            modpkg_ssri::from_data(data, "sha512").unwrap().to_string()
        );
        let key = Integrity::parse(&raw).unwrap();
        let (content, _) = modpkg_cacache::has_content(&config.cache(), &key)
            .unwrap()
            .unwrap();
        let hex = content.hex_digest();
        let file = config
            .cache()
            .join("content-v2/sha512")
            .join(&hex[..2])
            .join(&hex[2..4])
            .join(&hex[4..]);
        std::fs::write(file, b"broken").unwrap();
        assert!(fresh_packument(&path, &config).is_none());
        assert!(read_packument(&path, url, &config).is_err());
    }
}

#[cfg(test)]
mod conditional {
    use super::*;
    use std::{
        collections::BTreeMap,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };

    #[test]
    fn only_single_entity_tags_for_known_variants() {
        for value in ["*", "a", "\"a\", \"b\"", "W/\"a\"\r\nX-Test: 1", "W/\"?\""] {
            assert!(entity_tag(value).is_none());
        }
        for value in ["\"a\"", "W/\"a-b.c\""] {
            assert_eq!(entity_tag(value), Some(value));
        }
        let mut headers = HeaderMap::new();
        headers.insert("etag", "\"version\"".parse().unwrap());
        headers.insert("vary", "accept-language".parse().unwrap());
        assert!(CachePolicy::new(true, &headers).validator.is_none());
        headers.remove("vary");
        headers.append("etag", "\"duplicate\"".parse().unwrap());
        assert!(CachePolicy::new(true, &headers).validator.is_none());
        assert!(CachePolicy::new(false, &headers).validator.is_none());
    }

    #[test]
    fn revalidate_public_metadata_then_replace_then_forget() {
        let tmp = tempfile::tempdir().unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let registry = format!("http://{}/", server.local_addr().unwrap());
        let url = format!("{registry}fixture");
        let opts = BTreeMap::from([
            (
                "cache".into(),
                tmp.path().join("cache").display().to_string(),
            ),
            ("registry".into(), registry),
            ("fetch-retries".into(), "0".into()),
            ("fetch-timeout".into(), "3000".into()),
        ]);
        let config = Config::load_from(tmp.path(), &BTreeMap::new(), &opts, None).unwrap();
        let handle = std::thread::spawn(move || {
            for (expected, status, headers, body) in [
                (None, "200 OK", "ETag: W/\"first\"", r#"{"v":1}"#),
                (
                    Some("W/\"first\""),
                    "304 Not Modified",
                    "Cache-Control: max-age=300",
                    "",
                ),
                (
                    Some("W/\"first\""),
                    "200 OK",
                    "ETag: \"next\"",
                    r#"{"v":2}"#,
                ),
                (
                    Some("\"next\""),
                    "304 Not Modified",
                    "Cache-Control: no-store",
                    "",
                ),
            ] {
                let (mut socket, _) = server.accept().unwrap();
                let lines = BufReader::new(&socket)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|s| !s.is_empty())
                    .collect::<Vec<_>>();
                assert!(lines[0].starts_with("GET /fixture "));
                let found = lines.iter().find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("if-none-match")
                        .then(|| value.trim())
                });
                assert_eq!(found, expected);
                write!(
                    socket,
                    "HTTP/1.1 {status}\r\n{headers}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        assert_eq!(packument(&url, &config).unwrap()["v"], 1);
        assert_eq!(packument(&url, &config).unwrap()["v"], 1);
        assert_eq!(packument(&url, &config).unwrap()["v"], 1);
        assert_eq!(latest_packument(&url, &config).unwrap()["v"], 2);
        assert_eq!(packument(&url, &config).unwrap()["v"], 2);
        assert!(!index_path(&url, &config).unwrap().exists());
        handle.join().unwrap();
    }
}
