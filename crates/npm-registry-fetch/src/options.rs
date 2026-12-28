//! Opt-in GET behavior. Never write registry-supplied text to the terminal.
use crate::{Config, request_with};
use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};
use ureq::http::HeaderMap;
use url::Url;

type Logger<'a> = &'a dyn Fn(&str, &str, &str);

#[derive(Default)]
pub struct GetOptions<'a> {
    pub ignore_body: bool,
    /// Used only for diagnostics. The actual request URL still determines
    /// which credentials, if any, are allowed on the wire.
    pub spec: Option<&'a str>,
    /// Ask for npm's abbreviated install metadata. Other requests retain
    /// their normal Accept header, including full packument retries.
    pub install_metadata: bool,
    /// Cooperative cancellation between attempts and redirect hops. In-flight
    /// blocking socket operations remain subject to the configured timeout.
    pub signal: Option<&'a AtomicBool>,
    /// Level, heading and message. Notices are untrusted server text.
    pub log: Option<Logger<'a>>,
}

pub fn get_with_options(
    raw: &str,
    c: &Config,
    options: &GetOptions<'_>,
) -> io::Result<Option<Vec<u8>>> {
    request_with(raw, c, false, options.spec, options, |body| {
        let body = body.with_config().limit(256 * 1024 * 1024);
        if options.ignore_body {
            io::copy(&mut body.reader(), &mut io::sink())?;
            Ok(Some(None))
        } else {
            match body.read_to_vec() {
                Ok(data) => Ok(Some(Some(data))),
                Err(ureq::Error::Io(_) | ureq::Error::Timeout(_)) => Ok(None),
                Err(_) => Err(io::Error::other("failed to read registry response")),
            }
        }
    })
    .map(|p| p.0)
    .inspect_err(|err| {
        if err
            .get_ref()
            .is_some_and(|e| e.is::<super::errors::HttpError>())
        {
            options.report_scope_mismatch(raw, c);
        }
    })
}

// Only look up the names of config entries. A scoped registry on a
// different origin must never cause a credential value to be loaded.
fn auth_setting(url: &Url, c: &Config) -> Option<(String, &'static str)> {
    use url::Position;
    let mut key = format!("//{}", &url[Position::BeforeHost..Position::AfterPath]);
    while key.len() > 2 {
        let present = |name: &str| c.source(&format!("{key}:{name}")).is_some();
        for field in ["_authToken", "_auth", "username"] {
            if present(field) && (field != "username" || present("_password")) {
                return Some((key, field));
            }
        }
        if key.ends_with('/') {
            key.pop();
        } else {
            key.truncate(key.rfind('/').unwrap_or(0) + 1);
        }
    }
    None
}

fn scope_setting(spec: &str) -> Option<String> {
    let target = spec.rsplit_once("@npm:").map_or(spec, |(_, name)| name);
    let scope = target.strip_prefix('@')?.split_once('/')?.0;
    if scope.is_empty()
        || !scope
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b"-_.".contains(&ch))
    {
        return None;
    }
    Some(format!("@{scope}:registry"))
}

/// npm's registry-level credential selection for a package. This describes
/// the registry account, not permission to send a header to a tarball URL.
/// Transport always selects credentials separately by exact URL scope.
pub struct RegistryAccount<'a> {
    reg_key: String,
    auth_key: &'static str,
    scope_auth_key: Option<String>,
    config: &'a Config,
}

impl<'a> RegistryAccount<'a> {
    pub fn reg_key(&self) -> &str {
        &self.reg_key
    }

    pub fn auth_key(&self) -> &'static str {
        self.auth_key
    }

    pub fn scope_auth_key(&self) -> Option<&str> {
        self.scope_auth_key.as_deref()
    }

    /// Read only the selected registry's token, never a foreign scope's.
    pub fn token(&self) -> Option<&'a str> {
        if self.scope_auth_key.is_some() || self.auth_key != "_authToken" {
            return None;
        }
        self.config
            .get(&format!("{}:_authToken", self.reg_key))
            .filter(|value| !value.is_empty() && !value.contains("${"))
    }
}

pub fn registry_account<'a>(
    raw: &str,
    spec: Option<&str>,
    config: &'a Config,
) -> Option<RegistryAccount<'a>> {
    let url = super::checked_url(raw).ok()?;
    if url.scheme() != "https" {
        return None;
    }
    let (reg_key, auth_key, foreign) = if let Some((key, field)) = auth_setting(&url, config) {
        (key, field, false)
    } else {
        let setting = spec
            .and_then(scope_setting)
            .filter(|s| config.get(s).is_some());
        let name = setting.as_deref().unwrap_or("registry");
        if config.interpolated(name) {
            return None;
        }
        let registry = super::endpoint(config.get(name)?, "").ok()?;
        if registry.scheme() != "https" {
            return None;
        }
        let (key, field) = auth_setting(&registry, config)?;
        (key, field, registry.origin() != url.origin())
    };
    Some(RegistryAccount {
        scope_auth_key: foreign.then(|| reg_key.clone()),
        reg_key,
        auth_key,
        config,
    })
}

fn scope_auth_key(spec: &str, url: &Url, c: &Config) -> Option<(String, &'static str)> {
    let setting = scope_setting(spec)?;
    if c.interpolated(&setting) || auth_setting(url, c).is_some() {
        return None;
    }
    let registry = super::endpoint(c.get(&setting)?, "").ok()?;
    if registry.scheme() != "https" || registry.origin() == url.origin() {
        return None;
    }
    auth_setting(&registry, c)
}

impl GetOptions<'_> {
    fn report_scope_mismatch(&self, raw: &str, c: &Config) {
        let (Some(log), Some(spec), Ok(mut url)) = (self.log, self.spec, super::checked_url(raw))
        else {
            return;
        };
        let Some((key, _)) = scope_auth_key(spec, &url, c) else {
            return;
        };
        url.set_query(None);
        url.set_fragment(None);
        log(
            "warn",
            "registry",
            &redact(&format!(
                "No auth for URI, but auth present for scoped registry.\n\nURI: {url}\nScoped Registry Key: {key}\n\nMore info here: https://github.com/npm/cli/wiki/No-auth-for-URI,-but-auth-present-for-scoped-registry"
            )),
        );
    }

    pub(super) fn check(&self) -> io::Result<()> {
        if self.signal.is_some_and(|s| s.load(Ordering::Acquire)) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "AbortError"));
        }
        Ok(())
    }

    pub(super) fn observe(&self, url: &Url, status: u16, headers: &HeaderMap, start: Instant) {
        let Some(log) = self.log else { return };
        let header = |key: &str| headers.get(key).and_then(|v| v.to_str().ok());
        if let Some(notice) =
            header("npm-notice").filter(|s| s.len() <= 1024 && !s.chars().any(char::is_control))
        {
            log("notice", "", &redact(notice));
        }
        let mut clean = url.clone();
        clean.set_query(None);
        clean.set_fragment(None);
        if clean.password().is_some() {
            let _ = clean.set_password(Some("***"));
        }
        let url = redact(clean.as_str());
        let ms = start.elapsed().as_millis();
        if let Some(cache) = header("x-local-cache-status").filter(|v| {
            matches!(
                *v,
                "hit" | "miss" | "revalidated" | "stale" | "updated" | "skip"
            )
        }) {
            log("http", "cache", &format!("{url} {ms}ms (cache {cache})"));
        } else {
            let mut msg = format!("GET {status} {url} {ms}ms");
            if let Some(n) = header("x-fetch-attempts")
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|n| *n > 1)
            {
                msg.push_str(&format!(" attempt #{n}"));
            }
            log("http", "fetch", &msg);
        }
    }
}

// Elide the entire token even if its length changes.
fn redact(mut text: &str) -> String {
    let mut clean = String::new();
    while let Some((head, tail)) = text.split_once("npm_") {
        clean.push_str(head);
        clean.push_str("npm_***");
        text =
            tail.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    }
    clean.push_str(text);
    clean
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    #[test]
    fn redacted_log() {
        let logs = RefCell::new(Vec::new());
        let record = |level: &str, title: &str, msg: &str| {
            logs.borrow_mut().push(format!("{level} {title} {msg}"))
        };
        let opts = GetOptions {
            log: Some(&record),
            ..Default::default()
        };
        let url =
            Url::parse("http://username:password@example.com/foo/bar/baz?query=hidden#hidden")
                .unwrap();
        let mut headers = HeaderMap::new();
        opts.observe(&url, 200, &headers, Instant::now());
        headers.insert("x-local-cache-status", "hit".parse().unwrap());
        opts.observe(&url, 200, &headers, Instant::now());
        let token = Url::parse(&format!(
            "http://example.com/foo/bar/baz/npm_{}",
            "a".repeat(36)
        ))
        .unwrap();
        opts.observe(&token, 200, &HeaderMap::new(), Instant::now());
        let logs = logs.borrow();
        assert!(
            logs[0].starts_with("http fetch GET 200 http://username:***@example.com/foo/bar/baz ")
        );
        assert!(logs[1].starts_with("http cache http://username:***@example.com/foo/bar/baz "));
        assert!(logs[1].ends_with("ms (cache hit)"));
        assert!(logs[2].starts_with("http fetch GET 200 http://example.com/foo/bar/baz/npm_*** "));
        assert!(
            logs.iter()
                .all(|s| !s.contains("password") && !s.contains("hidden") && !s.contains("aaaa"))
        );
    }
}

#[cfg(test)]
mod scoped {
    use super::*;
    use std::collections::BTreeMap;

    // npm-registry-fetch test/auth.js:360,577. The expected rejections
    // are tracked separately from compatible upstream results.
    #[test]
    fn registry_auth_requires_https() {
        let tmp = tempfile::tempdir().unwrap();
        let registry = "https://my.custom.registry/here/";
        let key = "//my.custom.registry/here/:_authToken";
        let opts = BTreeMap::from([
            ("registry".into(), registry.into()),
            ("always-auth".into(), "false".into()),
            ("token".into(), "deadbeef".into()),
            ("//my.custom.registry/here/:token".into(), "nope".into()),
            (key.into(), "c0ffee".into()),
        ]);
        let cfg = Config::load_from(tmp.path(), &BTreeMap::new(), &opts, None).unwrap();
        let secure = "https://my.custom.registry/here/hello";
        let token = crate::get_auth(secure, &cfg).unwrap().unwrap();
        assert!(token.is_sensitive());
        assert!(token == "Bearer c0ffee");
        let plain = "http://my.custom.registry/here/hello";
        let error = crate::get_auth(plain, &cfg).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        for value in ["c0ffee", "deadbeef", "nope"] {
            assert!(!error.to_string().contains(value));
        }
    }

    #[test]
    fn scoped_registry_account_is_separate_from_transport_authorization() {
        // npm-registry-fetch/test/auth.js:577
        let tmp = tempfile::tempdir().unwrap();
        let here = "//scope-host.com/scope/host/";
        let other = "//other-scope-registry.com/other/scope/";
        let mut opts = BTreeMap::from([
            (
                "registry".into(),
                "https://registry.example.com/some/path/".into(),
            ),
            ("@scope:registry".into(), format!("https:{here}")),
            ("@other-scope:registry".into(), format!("https:{other}")),
            (format!("{here}:_authToken"), "c0ffee".into()),
            (format!("{other}:_authToken"), "cafebad".into()),
        ]);
        let raw = "https://scope-host.com/blahblah/bloobloo/foo.tgz";
        for (spec, key, foreign) in [
            (Some("@scope/foo"), here, false),
            (Some("@other-scope/foo"), other, true),
            (None, here, false),
        ] {
            if spec.is_none() {
                opts.insert("registry".into(), format!("https:{here}"));
            }
            let cfg = Config::load_from(tmp.path(), &BTreeMap::new(), &opts, None).unwrap();
            let account = registry_account(raw, spec, &cfg).unwrap();
            assert_eq!(account.reg_key, key);
            assert_eq!(account.auth_key, "_authToken");
            assert_eq!(account.scope_auth_key.as_deref(), foreign.then_some(other));
            assert_eq!(account.token(), (!foreign).then_some("c0ffee"));
            assert!(crate::get_auth(raw, &cfg).unwrap().is_none());
            assert!(registry_account("http://scope-host.com/", spec, &cfg).is_none());
        }
    }

    #[test]
    fn same_host_does_not_expand_registry_path() {
        let tmp = tempfile::tempdir().unwrap();
        let registry = "https://registry.example/team/";
        let other = "https://other.example/path/";
        let first = "//registry.example/team/:_authToken";
        let second = "//other.example/path/:_authToken";
        let opts = BTreeMap::from([
            ("registry".into(), registry.into()),
            ("@scope:registry".into(), registry.into()),
            ("@other:registry".into(), other.into()),
            (first.into(), "first".into()),
            (second.into(), "second".into()),
        ]);
        let cfg = Config::load_from(tmp.path(), &BTreeMap::new(), &opts, None).unwrap();
        let uri = Url::parse("https://registry.example/elsewhere/foo.tgz").unwrap();
        assert!(crate::get_auth(uri.as_str(), &cfg).unwrap().is_none());
        assert_eq!(scope_auth_key("@scope/foo", &uri, &cfg), None);
        assert_eq!(
            scope_auth_key("@other/foo", &uri, &cfg),
            Some(("//other.example/path/".into(), "_authToken"))
        );
        let inside = "https://registry.example/team/foo.tgz";
        let header = crate::get_auth(inside, &cfg).unwrap().unwrap();
        assert_eq!(header, "Bearer first");
    }

    #[test]
    fn scope_auth_key_aliases() {
        let tmp = tempfile::tempdir().unwrap();
        let opts = BTreeMap::from([
            (
                "@other-scope:registry".into(),
                "https://other-scope-registry.com/".into(),
            ),
            (
                "//other-scope-registry.com/:_authToken".into(),
                "fixture-one".into(),
            ),
            ("@scope:registry".into(), "https://scope-host.com/".into()),
            ("//scope-host.com/:_authToken".into(), "fixture-two".into()),
        ]);
        let cfg = Config::load_from(tmp.path(), &BTreeMap::new(), &opts, None).unwrap();
        let url = Url::parse("https://tarball-host.com/foo/foo.tgz").unwrap();
        for spec in [
            "@scope/foo@latest",
            "foo@npm:@scope/foo@latest",
            "@other-scope/foo@npm:@scope/foo@latest",
        ] {
            assert_eq!(
                scope_auth_key(spec, &url, &cfg),
                Some(("//scope-host.com/".into(), "_authToken"))
            );
            assert!(
                super::super::get_auth(url.as_str(), &cfg)
                    .unwrap()
                    .is_none()
            );
        }
        assert_eq!(
            scope_auth_key("@scope/foo@npm:foo@latest", &url, &cfg),
            None
        );
        let same = Url::parse("https://scope-host.com/foo.tgz").unwrap();
        assert_eq!(scope_auth_key("@scope/foo", &same, &cfg), None);
    }
}
