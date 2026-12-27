//! Public registry JSON replay for pacote and libnpmsearch. Reuse verified
//! npm cache records while keeping mod's own pointer files separate.
use super::{Config, Url};
use modpkg_ssri::Integrity;
use serde_json::Value;
use std::path::Path;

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
fn cache_packument(path: &Path, bytes: &[u8], c: &Config) -> std::io::Result<()> {
    use std::io::Write;
    let digest = modpkg_ssri::from_data(bytes, "sha512")?.to_string();
    modpkg_cacache::write(&c.cache(), &Integrity::parse(&digest)?, bytes)?;
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(digest.as_bytes())?;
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
    let (bytes, cacheable) = super::get_buffered(url, c, false, None, &options)?;
    let pack = serde_json::from_slice(&bytes).map_err(|e| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, format!("EJSONPARSE: {e}"))
    })?;
    Ok((pack, cacheable))
}

pub fn packument(url: &str, c: &Config) -> Result<Value, String> {
    let shared = super::public_metadata(url, c).map_err(|e| e.to_string())?;
    fetch(url, c, shared)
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
    fetch(url.as_str(), c, shared)
}
fn fetch(url: &str, c: &Config, shared: bool) -> Result<Value, String> {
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
    let (bytes, cacheable) = super::request_get(url, c, false).map_err(|e| e.to_string())?;
    let pack = serde_json::from_slice(&bytes).map_err(|e| format!("EJSONPARSE: {e}"))?;
    if shared && cacheable {
        cache_packument(&path, &bytes, c).map_err(|e| e.to_string())?;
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
        cache_packument(&path, br#"{"name":"p"}"#, &c).unwrap();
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
