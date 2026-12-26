//! Public registry metadata path from pacote/lib/registry.js.
use globset::GlobBuilder;
use modpkg_config::Config;
use modpkg_npm_package_arg::{Kind, resolve};
use modpkg_npm_pick_manifest::{Options, pick_manifest, timestamp};
use modpkg_ssri::{Hash, Integrity};
use serde_json::Value;
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

fn cutoff(c: &Config, name: &str, now: i64) -> Result<Option<i64>, String> {
    for pattern in c.get_all("min-release-age-exclude") {
        let matcher = GlobBuilder::new(pattern)
            .literal_separator(true)
            .build()
            .map_err(|_| "invalid min-release-age-exclude pattern")?
            .compile_matcher();
        if matcher.is_match(name) {
            return Ok(None);
        }
    }
    if c.source("before") >= c.source("min-release-age") {
        return match c.get("before") {
            Some(v) if v != "null" => timestamp(v)
                .map(Some)
                .ok_or_else(|| "invalid before timestamp".into()),
            _ => Ok(None),
        };
    }
    let days = c.get("min-release-age").unwrap_or("0");
    if days == "null" {
        return Ok(None);
    }
    let days = days
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .ok_or("invalid min-release-age")?;
    if days == 0.0 {
        return Ok(None);
    }
    Ok(Some(now.saturating_sub((days * 86_400_000.0) as i64)))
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

/// URL keys point to cacache integrity objects, never credential-bearing URLs.
/// This index is private to mod and does not overwrite npm's index-v5.
fn index_path(url: &str, c: &Config) -> std::io::Result<std::path::PathBuf> {
    let key = modpkg_ssri::from_data(url.as_bytes(), "sha256")?
        .digest
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    Ok(c.cache().join("mod-packuments-v1").join(key))
}
fn read_packument(path: &Path, url: &str, c: &Config) -> std::io::Result<Value> {
    let hash = match std::fs::read_to_string(path) {
        Ok(hash) => hash,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            use modpkg_cacache::entry_index::{HTTP_KEY, find, read_entry};
            let item = find(&c.cache(), &format!("{HTTP_KEY}{url}"))?
                .filter(|item| {
                    let metadata = &item["metadata"];
                    metadata["url"] == url
                        && metadata["status"].as_u64().unwrap_or(200) == 200
                        && metadata["reqHeaders"].as_object().is_none_or(|headers| {
                            !headers.keys().any(|k| {
                                k.eq_ignore_ascii_case("authorization")
                                    || k.eq_ignore_ascii_case("cookie")
                            })
                        })
                })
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
    if !modpkg_npm_registry_fetch::public_metadata(url, c)? {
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
pub fn packument(url: &str, c: &Config) -> Result<Value, String> {
    let shared = modpkg_npm_registry_fetch::public_metadata(url, c).map_err(|e| e.to_string())?;
    let path = index_path(url, c).map_err(|e| e.to_string())?;
    if shared && (c.offline() || c.get("prefer-offline") == Some("true")) {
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
    let bytes = modpkg_npm_registry_fetch::get_with_config(url, c).map_err(|e| e.to_string())?;
    let pack = serde_json::from_slice(&bytes).map_err(|e| format!("EJSONPARSE: {e}"))?;
    if shared {
        cache_packument(&path, &bytes, c).map_err(|e| e.to_string())?;
    }
    Ok(pack)
}

pub fn pick_options(config: &Config, name: &str) -> Result<Options, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis() as i64;
    Ok(Options {
        before: cutoff(config, name, now)?,
        default_tag: config.get("tag").unwrap_or("latest").into(),
        node_version: config.get("node-version").map(String::from),
        npm_version: config.get("npm-version").map(String::from),
        ..Default::default()
    })
}

pub fn manifest(config: &Config, name: &str, spec: &str) -> Result<Value, String> {
    let request = resolve(Some(name), spec, Path::new(".")).map_err(|e| e.to_string())?;
    // Alias installation paths belong to Arborist. Registry selection, age exemptions,
    // package identity and version selection refer to the original package.
    let request = request.sub_spec.as_deref().unwrap_or(&request);
    let name = request
        .name
        .as_deref()
        .ok_or("missing registry package name")?;
    let spec = request.fetch_spec.as_deref().unwrap_or(&request.raw_spec);
    if !matches!(request.kind, Kind::Tag | Kind::Version | Kind::Range) {
        return Err("ENOTSUP: expected registry package".into());
    }
    let escaped = request
        .escaped_name
        .as_deref()
        .ok_or("invalid package name")?;
    let url = format!(
        "{}/{}",
        config.registry_for(name).trim_end_matches('/'),
        escaped
    );

    let opts = pick_options(config, name)?;
    let pack = packument(&url, config)?;
    let mut selected =
        pick_manifest(&pack, spec, &opts).map_err(|e| format!("{}: {}", e.code, e.message))?;
    let v = selected["version"]
        .as_str()
        .ok_or("EMANIFESTMISMATCH: missing version")?;
    if selected["name"] != name
        || pack["versions"][v]["dist"] != selected["dist"]
        || selected["_id"]
            .as_str()
            .is_some_and(|id| id != format!("{name}@{v}"))
    {
        return Err(format!("EMANIFESTMISMATCH: {name}@{v}"));
    }
    let dist = &selected["dist"];
    let resolved = dist["tarball"]
        .as_str()
        .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
        .ok_or("invalid dist.tarball")?
        .to_string();
    selected["integrity"] = integrity(dist)?.into();
    selected["resolved"] = resolved.into();
    Ok(selected)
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
            timestamp("2000-01-01")
        );
        env.insert("npm_config_min_release_age".into(), "2".into());
        let c = load(&env);
        assert_eq!(cutoff(&c, "foo", 172_800_001).unwrap(), Some(1));
        assert_eq!(cutoff(&c, "@local/pkg", 123).unwrap(), None);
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
