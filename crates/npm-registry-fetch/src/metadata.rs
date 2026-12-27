//! Public registry JSON replay for pacote and libnpmsearch. Reuse verified
//! npm cache records while keeping mod's own pointer files separate.
use super::{Config, Url};
use modpkg_ssri::Integrity;
use serde_json::Value;
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use ureq::http::HeaderMap;

const FRESH_UNTIL: &str = "?mod-fresh-until=";
const DAY: u64 = 24 * 60 * 60;
fn now() -> Option<u64> {
    Some(SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs())
}

pub(super) struct CachePolicy {
    pub cacheable: bool,
    expires: Option<u64>,
}
impl CachePolicy {
    pub(super) fn new(cacheable: bool, headers: &HeaderMap) -> Self {
        Self {
            cacheable,
            expires: if cacheable { expires(headers) } else { None },
        }
    }
}

// Only explicit max-age makes a public response reusable online. Ignore
// unknown Vary combinations and ambiguous or repeated freshness directives.
fn expires(headers: &HeaderMap) -> Option<u64> {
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
    for header in headers.get_all("vary") {
        if header.to_str().ok()?.split(',').any(|name| {
            !["accept", "accept-encoding"]
                .iter()
                .any(|k| name.trim().eq_ignore_ascii_case(k))
        }) {
            return None;
        }
    }
    let mut ages = headers.get_all("age").iter();
    let age = match ages.next() {
        None => 0,
        Some(value) if ages.next().is_none() => value.to_str().ok()?.trim().parse().ok()?,
        _ => return None,
    };
    let seconds = lifetime.checked_sub(age)?.min(DAY);
    if seconds == 0 {
        return None;
    }
    now()?.checked_add(seconds)
}

fn fresh_packument(path: &Path, c: &Config) -> Option<Value> {
    let marker = std::fs::read_to_string(path).ok()?;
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
fn read_packument(path: &Path, url: &str, c: &Config) -> std::io::Result<Value> {
    let hash = match std::fs::read_to_string(path) {
        Ok(hash) => hash,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            use modpkg_cacache::entry_index::{HTTP_KEY, find, read_entry};
            let item = find(&c.cache(), &format!("{HTTP_KEY}{url}"))?
                .filter(|item| public_record(&item["metadata"], url))
                .ok_or(e)?;
            return Ok(serde_json::from_slice(&read_entry(&c.cache(), &item)?)?);
        }
        Err(e) => return Err(e),
    };
    let key = Integrity::parse(&hash)?;
    let bytes = modpkg_cacache::read(&c.cache(), &key)?;
    Ok(serde_json::from_slice(&bytes)?)
}
fn cache_packument(
    path: &Path,
    bytes: &[u8],
    c: &Config,
    expires: Option<u64>,
) -> std::io::Result<()> {
    use std::io::Write;
    let digest = modpkg_ssri::from_data(bytes, "sha512")?.to_string();
    modpkg_cacache::write(&c.cache(), &Integrity::parse(&digest)?, bytes)?;
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(digest.as_bytes())?;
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
/// Request a specific metadata representation for an in-memory fetcher.
/// Abbreviated responses must never enter the full-document disk index.
pub fn request_packument(url: &str, c: &Config, full: bool) -> std::io::Result<(Value, bool)> {
    let options = super::GetOptions {
        install_metadata: !full,
        ..Default::default()
    };
    let (bytes, policy) = super::get_buffered(url, c, false, None, &options)?;
    let pack = serde_json::from_slice(&bytes).map_err(|e| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, format!("EJSONPARSE: {e}"))
    })?;
    Ok((pack, policy.cacheable))
}

pub fn packument(url: &str, c: &Config) -> Result<Value, String> {
    let shared = super::public_metadata(url, c).map_err(|e| e.to_string())?;
    fetch(url, c, shared, false)
}
/// Commands such as view and outdated request the current version listing
/// even within max-age. An explicit offline preference still takes priority.
pub fn latest_packument(url: &str, c: &Config) -> Result<Value, String> {
    let shared = super::public_metadata(url, c).map_err(|e| e.to_string())?;
    fetch(url, c, shared, true)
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
    fetch(url.as_str(), c, shared, false)
}
fn fetch(url: &str, c: &Config, shared: bool, refresh: bool) -> Result<Value, String> {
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
    if shared
        && !refresh
        && !c.prefer_offline()
        && c.get("prefer-online") != Some("true")
        && c.get("cache-max")
            .and_then(|s| s.parse::<i64>().ok())
            .is_none_or(|v| v > 0)
        && let Some(pack) = fresh_packument(&path, c)
    {
        return Ok(pack);
    }
    let (bytes, policy) =
        super::get_buffered(url, c, false, None, &Default::default()).map_err(|e| e.to_string())?;
    let pack = serde_json::from_slice(&bytes).map_err(|e| format!("EJSONPARSE: {e}"))?;
    if shared && policy.cacheable {
        cache_packument(&path, &bytes, c, policy.expires).map_err(|e| e.to_string())?;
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
        cache_packument(&path, br#"{"name":"p"}"#, &c, None).unwrap();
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
    fn old_expired_and_corrupt_pointers_do_not_count_as_fresh() {
        let tmp = tempfile::tempdir().unwrap();
        let opts = BTreeMap::from([("cache".into(), tmp.path().display().to_string())]);
        let config = Config::load_from(tmp.path(), &BTreeMap::new(), &opts, None).unwrap();
        let url = "https://example.invalid/hello";
        let path = index_path(url, &config).unwrap();
        let data = br#"{"ok":true}"#;
        for stale in [None, Some(0), Some(u64::MAX)] {
            cache_packument(&path, data, &config, stale).unwrap();
            assert!(fresh_packument(&path, &config).is_none());
            assert_eq!(read_packument(&path, url, &config).unwrap()["ok"], true);
        }
        cache_packument(&path, data, &config, Some(now().unwrap() + 300)).unwrap();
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
