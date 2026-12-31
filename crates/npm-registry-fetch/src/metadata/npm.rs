//! Create-only interoperability with npm/cli's make-fetch-happen request cache.
//! Install and view request a full document. A compact exec entry may only
//! contain the bytes from its own, separately negotiated public response.
use super::{Config, HeaderMap, Integrity, SystemTime, UNIX_EPOCH, Value};
use crate::{checked_url, endpoint, in_registry, public_metadata};
use modpkg_cacache::entry_index::{HTTP_KEY, SeedEntry, seed_variants};
use serde_json::json;
use std::io;

pub(crate) const FULL_JSON: &str = "application/json";
pub(crate) const COMPACT_ACCEPT: &str =
    "application/vnd.npm.install-v1+json; q=1.0, application/json; q=0.8, */*";
const COMPACT_TYPE: &str = "application/vnd.npm.install-v1+json";

pub(super) struct Compact {
    pub(super) seed: Seed,
    pub(super) bytes: Vec<u8>,
}

pub(super) struct Seed {
    control: String,
    content_type: String,
    received: u64,
    time: u64,
    expires: u64,
}

fn now_millis() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}

impl Seed {
    pub(super) fn from_headers(headers: &HeaderMap) -> Option<Self> {
        Self::at(headers, now_millis()?)
    }

    pub(super) fn from_compact_headers(headers: &HeaderMap) -> Option<Self> {
        Self::at_variant(headers, now_millis()?, true)
    }

    fn at(headers: &HeaderMap, received: u64) -> Option<Self> {
        Self::at_variant(headers, received, false)
    }

    fn at_variant(headers: &HeaderMap, received: u64, compact: bool) -> Option<Self> {
        // Only direct, anonymous 200 responses with an explicit unexpired
        // lifetime reach this point. Skip uncertain variants and encodings.
        if [
            "age",
            "content-encoding",
            "content-range",
            "expires",
            "pragma",
            "proxy-authenticate",
            "set-cookie2",
            "vary",
            "www-authenticate",
        ]
        .iter()
        .any(|name| headers.contains_key(*name))
        {
            return None;
        }
        let mut types = headers.get_all("content-type").iter();
        let content_type = types.next()?.to_str().ok()?;
        if (content_type != FULL_JSON && !(compact && content_type == COMPACT_TYPE))
            || types.next().is_some()
        {
            return None;
        }
        let mut controls = headers.get_all("cache-control").iter();
        let control = controls.next()?.to_str().ok()?;
        let mut public = false;
        let mut lifetime = None;
        for directive in control.split(',').map(str::trim) {
            if !public && directive.eq_ignore_ascii_case("public") {
                public = true;
            } else if lifetime.is_none()
                && let Some((key, value)) = directive.split_once('=')
                && key.eq_ignore_ascii_case("max-age")
                && value.bytes().all(|b| b.is_ascii_digit())
                && let Ok(seconds) = value.parse::<u64>()
                && (1..=super::DAY).contains(&seconds)
            {
                lifetime = Some(seconds);
            } else {
                return None;
            }
        }
        if controls.next().is_some() || !public {
            return None;
        }
        // make-fetch-happen uses metadata.time as the start of max-age
        // without subtracting Date. Keep the receipt time on the outer
        // record and the earlier freshness origin on the inner record.
        let time = super::response_time(headers, received)?;
        let expires = time.checked_add(lifetime? * 1000)?;
        (received < expires).then(|| Self {
            content_type: content_type.into(),
            control: control.to_owned(),
            received,
            time,
            expires,
        })
    }

    pub(super) fn publish(
        self,
        c: &Config,
        url: &str,
        pack: &Value,
        digest: &Integrity,
        size: usize,
    ) -> io::Result<bool> {
        self.publish_variants(c, url, pack, digest, size, None)
    }

    fn fresh(&self) -> bool {
        now_millis().is_some_and(|now| (self.received..self.expires).contains(&now))
    }

    fn record(&self, url: &str, compact: bool) -> Value {
        json!({
            "time": self.time, "url": url,
            "reqHeaders": {"accept": if compact { COMPACT_ACCEPT } else { FULL_JSON }},
            "resHeaders": {"content-type": self.content_type, "cache-control": self.control},
            "options": {"compress": true},
            "modpkg": if compact { "compact-json-v1" } else { "full-json-v1" }
        })
    }

    pub(super) fn publish_variants(
        &self,
        c: &Config,
        url: &str,
        pack: &Value,
        digest: &Integrity,
        size: usize,
        compact: Option<Compact>,
    ) -> io::Result<bool> {
        // A slow body or clock change can invalidate either observation.
        if !eligible(c, url, pack) || !self.fresh() {
            return Ok(false);
        }
        let compact = compact.filter(|source| source.seed.fresh());
        let earlier = compact
            .as_ref()
            .map(|source| -> io::Result<_> {
                let sri = Integrity::parse(
                    &modpkg_ssri::from_data(&source.bytes, "sha512")?.to_string(),
                )?;
                modpkg_cacache::write(&c.cache(), &sri, &source.bytes)?;
                Ok((sri, source))
            })
            .transpose()?;
        seed_variants(
            &c.cache(),
            &format!("{HTTP_KEY}{url}"),
            earlier.as_ref().map(|(sri, s)| SeedEntry {
                integrity: sri,
                size: s.bytes.len(),
                time: s.seed.received,
                metadata: s.seed.record(url, true),
            }),
            SeedEntry {
                integrity: digest,
                size,
                time: self.received,
                metadata: self.record(url, false),
            },
        )
    }
}

pub(super) fn valid_name(name: &str) -> bool {
    let safe_name = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
    };
    match name.strip_prefix('@').and_then(|s| s.split_once('/')) {
        Some((scope, pkg)) => safe_name(scope) && safe_name(pkg),
        None => safe_name(name),
    }
}

pub(super) fn eligible(c: &Config, url: &str, pack: &Value) -> bool {
    let (Some(name), Some(versions)) = (pack["name"].as_str(), pack["versions"].as_object()) else {
        return false;
    };
    let Ok(parsed) = checked_url(url) else {
        return false;
    };
    if parsed.scheme() != "https" && parsed.host_str() != Some("127.0.0.1") {
        return false;
    }
    let registry = c.registry_for(name);
    let public = |doc: &Value| {
        doc.get("private").is_none_or(|v| v == false)
            && ["_auth", "_authToken", "_password", "password", "token"]
                .iter()
                .all(|key| doc.get(*key).is_none())
    };
    valid_name(name)
        && public(pack)
        && !versions.is_empty()
        && endpoint(registry, &name.replace('/', "%2f")).is_ok_and(|u| u.as_str() == url)
        && public_metadata(url, c).unwrap_or(false)
        && versions.iter().all(|(number, version)| {
            version["name"] == name
                && version["version"] == number.as_str()
                && public(version)
                && version["dist"]["tarball"]
                    .as_str()
                    .is_some_and(|raw| in_registry(registry, raw))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::{CachePolicy, cacheable};
    use modpkg_cacache::entry_index::{bucket_path, delete};
    use std::{collections::BTreeMap, fs};

    fn headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("content-type", FULL_JSON.parse().unwrap());
        headers.insert("cache-control", "public, max-age=60".parse().unwrap());
        headers
    }

    #[test]
    fn explicitly_negotiated_compact_can_use_vendor_type_but_full_cannot() {
        let mut input = headers();
        input.insert("content-type", COMPACT_TYPE.parse().unwrap());
        let mut policy = CachePolicy::new(cacheable(&input), &input);
        policy.consider_npm(&input);
        assert!(policy.npm.is_none());
        policy.consider_compact(&input);
        let seed = policy.npm.unwrap();
        let meta = seed.record("https://reg.example/demo", true);
        assert_eq!(meta["resHeaders"]["content-type"], COMPACT_TYPE);
        assert_eq!(meta["reqHeaders"]["accept"], COMPACT_ACCEPT);
        for (name, value) in [
            ("vary", "Accept"),
            ("cache-control", "private, max-age=60"),
            ("content-type", "text/json"),
            ("set-cookie", "flag=1"),
        ] {
            let mut headers = input.clone();
            headers.insert(name, value.parse().unwrap());
            let mut guarded = CachePolicy::new(cacheable(&headers), &headers);
            guarded.consider_compact(&headers);
            assert!(guarded.npm.is_none(), "{name}");
        }
    }

    #[test]
    fn only_fresh_explicit_public_json_is_eligible() {
        let allowed = |headers: &HeaderMap, direct: bool| {
            let mut policy = CachePolicy::new(direct && cacheable(headers), headers);
            policy.consider_npm(headers);
            policy.npm.is_some()
        };
        assert!(allowed(&headers(), true));
        assert!(!allowed(&headers(), false));
        for name in ["content-type", "cache-control"] {
            let mut input = headers();
            input.remove(name);
            assert!(!allowed(&input, true));
            let mut input = headers();
            let duplicate = input[name].clone();
            input.append(name, duplicate);
            assert!(!allowed(&input, true));
        }
        for value in [
            "max-age=60",
            "public",
            "private, max-age=60",
            "public, max-age=0",
            "public, max-age=86401",
            "public, max-age=60, no-cache",
            "public, max-age=60, no-store",
            "public, max-age=60, private",
            "public, max-age=60, unknown",
            "public, max-age=60, max-age=60",
        ] {
            let mut input = headers();
            input.insert("cache-control", value.parse().unwrap());
            assert!(!allowed(&input, true), "{value}");
        }
        for name in [
            "age",
            "authorization",
            "content-encoding",
            "content-range",
            "content-type",
            "cookie",
            "expires",
            "npm-otp",
            "pragma",
            "proxy-authenticate",
            "proxy-authorization",
            "set-cookie",
            "set-cookie2",
            "vary",
            "www-authenticate",
        ] {
            let mut input = headers();
            input.insert(name, "accept".parse().unwrap());
            assert!(!allowed(&input, true), "{name}");
        }
    }

    fn config(root: &std::path::Path, registry: &str, auth: bool) -> Config {
        let mut options = BTreeMap::from([
            ("cache".into(), root.join("cache").display().to_string()),
            ("registry".into(), registry.to_string()),
        ]);
        if auth {
            options.insert("//reg.example/:_authToken".into(), "synthetic".into());
        }
        Config::load_from(root, &BTreeMap::new(), &options, None).unwrap()
    }

    #[test]
    fn package_identity_only_for_registry_packuments() {
        let root = tempfile::tempdir().unwrap();
        let c = config(root.path(), "https://reg.example/prefix/", false);
        let name = |raw: &str| super::super::package_name(&checked_url(raw).unwrap(), &c);
        assert_eq!(
            name("https://reg.example/prefix/@foo%2fbar").as_deref(),
            Some("@foo/bar")
        );
        for url in [
            "https://reg.example/prefix/-/v1/search?text=foo",
            "https://reg.example/prefix/foo/-/foo-1.0.0.tgz",
            "https://reg.example/prefix/foo%2fbar",
            "https://reg.example/other/foo",
            "https://elsewhere.example/prefix/foo",
        ] {
            assert_eq!(name(url), None, "{url}");
        }
    }

    fn packument() -> Value {
        json!({
            "name":"demo",
            "versions":{"1.0.0":{"name":"demo","version":"1.0.0",
                "dist":{"tarball":"https://reg.example/demo/-/demo-1.0.0.tgz"}}}
        })
    }

    #[test]
    fn require_matching_public_registry_and_public_manifests() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config(temp.path(), "https://reg.example/", false);
        let url = "https://reg.example/demo";
        assert!(eligible(&cfg, url, &packument()));
        let private = config(temp.path(), "https://reg.example/", true);
        assert!(!eligible(&private, url, &packument()));
        for bad in [
            "https://else.example/demo",
            "https://reg.example/other",
            "https://reg.example/-/v1/search?text=demo",
            "https://reg.example/demo?token=example",
            "https://reg.example/demo#fragment",
            "https://user:pass@reg.example/demo",
        ] {
            assert!(!eligible(&cfg, bad, &packument()), "{bad}");
        }
        let http = config(temp.path(), "http://reg.example/", false);
        assert!(!eligible(&http, "http://reg.example/demo", &packument()));
        for (pointer, value) in [
            ("/name", json!("other")),
            ("/versions", json!({})),
            ("/versions/1.0.0/name", json!("other")),
            ("/versions/1.0.0/version", json!("2.0.0")),
            (
                "/versions/1.0.0/dist/tarball",
                json!("https://x.example/demo"),
            ),
            (
                "/versions/1.0.0/dist/tarball",
                json!("https://a:b@reg.example/demo"),
            ),
            (
                "/versions/1.0.0/dist/tarball",
                json!("https://reg.example/demo?token=secret"),
            ),
        ] {
            let mut pack = packument();
            *pack.pointer_mut(pointer).unwrap() = value;
            assert!(!eligible(&cfg, url, &pack));
        }
        for path in ["", "/versions/1.0.0"] {
            for key in [
                "private",
                "_auth",
                "_authToken",
                "_password",
                "password",
                "token",
            ] {
                let mut pack = packument();
                pack.pointer_mut(path).unwrap()[key] = true.into();
                assert!(!eligible(&cfg, url, &pack));
            }
        }
    }

    #[test]
    fn response_age_is_preserved_at_millisecond_precision() {
        let mut input = headers();
        let origin = 784_111_777_000;
        let received = origin + 10_123;
        let local = Seed::at(&input, received).unwrap();
        assert_eq!(local.time, received);
        assert_eq!(local.expires, received + 60_000);
        input.insert("date", "Sun, 06 Nov 1994 08:49:37 GMT".parse().unwrap());
        let dated = Seed::at(&input, received).unwrap();
        assert_eq!(dated.received, received);
        assert_eq!(dated.time, origin);
        assert_eq!(dated.expires, origin + 60_000);
        assert!(Seed::at(&input, origin + 60_000).is_none());
        let early = Seed::at(&input, origin - 567).unwrap();
        assert_eq!(early.time, origin - 567);
        input.insert("date", "invalid".parse().unwrap());
        assert!(Seed::at(&input, received).is_none());
    }

    #[test]
    fn never_replace_an_existing_bucket_or_deletion() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config(temp.path(), "https://reg.example/", false);
        let url = "https://reg.example/demo";
        let cache = cfg.cache();
        let key = format!("{HTTP_KEY}{url}");
        let path = bucket_path(&cache, &key).unwrap();
        let pack = packument();
        let data = pack.to_string();
        let hash = modpkg_ssri::from_data(data.as_bytes(), "sha512").unwrap();
        let integrity = Integrity::parse(&hash.to_string()).unwrap();
        modpkg_cacache::write(&cache, &integrity, data.as_bytes()).unwrap();
        let publish = || {
            Seed::from_headers(&headers())
                .unwrap()
                .publish(&cfg, url, &pack, &integrity, data.len())
                .unwrap()
        };
        let expired = Seed::at(&headers(), 1).unwrap();
        assert!(
            !expired
                .publish(&cfg, url, &pack, &integrity, data.len())
                .unwrap()
        );
        assert!(!path.exists());
        assert!(publish());
        let original = fs::read(&path).unwrap();
        assert!(!publish());
        assert_eq!(fs::read(&path).unwrap(), original);
        delete(&cache, &key, false).unwrap();
        let deleted = fs::read(&path).unwrap();
        assert!(!publish());
        assert_eq!(fs::read(&path).unwrap(), deleted);
        fs::write(&path, []).unwrap();
        assert!(!publish());
        assert_eq!(fs::metadata(path).unwrap().len(), 0);
    }
}
