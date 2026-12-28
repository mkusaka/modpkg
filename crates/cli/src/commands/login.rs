//! npm/cli lib/commands/login.js and npm-profile web and legacy login.
//! Show only the browser challenge, never the poll URL.
use modpkg_config::{Config, Source, nerf_dart};
use modpkg_npm_registry_fetch::web_login::{self, Response};
use serde_json::Value;
use std::{collections::BTreeMap, time::Duration};
use url::Url;

// npm-profile replaceDoneUrlOrigin. A mirror can return the canonical npm
// polling URL even though the login session belongs to the mirror.
fn poll_url(registry: &Url, done: Url) -> Url {
    if done.host_str() != Some("registry.npmjs.org") {
        return done;
    }
    let mut poll = registry.clone();
    let prefix = registry.path().trim_end_matches('/');
    let path = done.path();
    if path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|s| s.starts_with('/'))
    {
        poll.set_path(path);
    } else {
        poll.set_path(&format!("{prefix}{path}"));
    }
    poll.set_query(done.query());
    poll
}

mod terminal;
pub(super) use terminal::secret;

#[cfg(test)]
fn login_web(
    cfg: &Config,
    request: impl FnMut(&Url, bool) -> Result<Response, String>,
    open: impl FnOnce(&Url),
) -> Result<(), String> {
    login_with(cfg, request, open, None)
}

type Legacy<'a> = &'a mut dyn FnMut(&Url) -> Result<String, String>;

fn login_with(
    cfg: &Config,
    mut request: impl FnMut(&Url, bool) -> Result<Response, String>,
    open: impl FnOnce(&Url),
    legacy: Option<Legacy<'_>>,
) -> Result<(), String> {
    let invalid = "ELOGIN: invalid web login response";
    let (registry, scope) = super::logout::registry(cfg)?;
    if cfg.get("auth-type") == Some("legacy") {
        let authenticate =
            legacy.ok_or("ENOTSUP: legacy login requires an interactive provider")?;
        return save_login(cfg, &registry, scope, authenticate(&registry)?);
    }
    let url = super::ping::endpoint(registry.as_str(), "-/v1/login")?;
    let status_error = |status| format!("ELOGIN: registry login request failed with HTTP {status}");
    let bytes = match request(&url, true)? {
        Response::UnexpectedStatus(404) => {
            let authenticate = legacy.ok_or_else(|| status_error(404))?;
            return save_login(cfg, &registry, scope, authenticate(&registry)?);
        }
        Response::UnexpectedStatus(status) => return Err(status_error(status)),
        Response::Pending(_) => return Err(invalid.into()),
        Response::Complete(bytes) => bytes,
    };
    let start: Value = serde_json::from_slice(&bytes).map_err(|_| invalid)?;
    let link = |name: &str| -> Result<Url, String> {
        let raw = start[name].as_str().ok_or(invalid)?;
        let url = Url::parse(raw).map_err(|_| invalid)?;
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || raw.chars().any(char::is_control)
        {
            return Err(invalid.into());
        }
        Ok(url)
    };
    let challenge = link("loginUrl")?;
    let done = poll_url(&registry, link("doneUrl")?);
    let official = registry.host_str() == Some("registry.npmjs.org")
        && matches!(challenge.host_str(), Some("www.npmjs.com" | "npmjs.com"))
        && challenge.port().is_none();
    if done.origin() != registry.origin()
        || (!official && challenge.origin() != registry.origin())
        || done == challenge
        || challenge.query().is_some()
    {
        return Err(invalid.into());
    }
    open(&challenge);
    let deadline = std::time::Instant::now() + Duration::from_secs(300);
    let token = loop {
        if std::time::Instant::now() >= deadline {
            return Err("ETIMEDOUT: login expired".into());
        }
        match request(&done, false)? {
            Response::UnexpectedStatus(status) => return Err(status_error(status)),
            Response::Pending(seconds) => std::thread::sleep(Duration::from_secs(seconds)),
            Response::Complete(bytes) => {
                let mut result: Value = serde_json::from_slice(&bytes).map_err(|_| invalid)?;
                let Value::String(token) = result.get_mut("token").ok_or(invalid)?.take() else {
                    return Err(invalid.into());
                };
                break token;
            }
        }
    };
    save_login(cfg, &registry, scope, token)
}

pub(super) fn save_login(
    cfg: &Config,
    registry: &Url,
    scope: Option<String>,
    token: String,
) -> Result<(), String> {
    if token.is_empty()
        || !token
            .bytes()
            .all(|c| c.is_ascii_graphic() && !matches!(c, b'$' | b'"' | b'\'' | b'\\'))
    {
        return Err("ELOGIN: invalid web login response".into());
    }
    let prefix = nerf_dart(registry.as_str()).map_err(|_| "invalid registry")?;
    let mut changes = BTreeMap::from([(format!("{prefix}:_authToken"), token)]);
    for key in ["_auth", "username", "_password", "always-auth"] {
        changes.insert(format!("{prefix}:{key}"), String::new());
    }
    changes.insert("_token".into(), String::new());
    if let Some(scope) = scope {
        // Keep the registry spelling in npmrc, including a missing trailing
        // slash. Only requests and auth keys need a normalized endpoint.
        let value = cfg
            .get(&scope)
            .filter(|_| cfg.source("registry") != Some(Source::Cli))
            .or_else(|| cfg.get("registry"))
            .ok_or("invalid registry")?;
        changes.insert(scope, value.into());
    }
    cfg.save(Source::User, &changes).map_err(|e| e.to_string())
}
pub fn login(args: &[String]) -> Result<(), String> {
    let (cfg, fields) = super::config::parse_options(args)?;
    if !fields.is_empty()
        || cfg
            .get("auth-type")
            .is_some_and(|s| !matches!(s, "web" | "legacy"))
    {
        return Err(
            "EUSAGE: mod login [--auth-type=web|legacy] [--scope scope] [--registry url]".into(),
        );
    }
    login_with(
        &cfg,
        |url, start| {
            web_login::request(url.as_str(), &cfg, start)
                .map_err(|_| "ELOGIN: registry login request failed".into())
        },
        |url| eprintln!("Log in at {url}"),
        Some(&mut |url| terminal::authenticate(&cfg, url)),
    )?;
    println!("Logged in successfully.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn mock_login_and_poll() {
        let d = tempfile::tempdir().unwrap();
        let env = BTreeMap::from([
            ("HOME".into(), d.path().display().to_string()),
            ("PREFIX".into(), d.path().display().to_string()),
        ]);
        let cli = BTreeMap::from([
            ("registry".into(), "https://example.invalid/".into()),
            ("scope".into(), "team".into()),
        ]);
        let file = d.path().join(".npmrc");
        fs::write(&file, "fund=true\n//example.invalid/:username=test\n").unwrap();
        let cfg = Config::load_from(d.path(), &env, &cli, None).unwrap();
        let start=br#"{"loginUrl":"https://example.invalid/challenge","doneUrl":"https://example.invalid/poll"}"#;
        let mut polls = 0;
        login_web(
            &cfg,
            |url, initial| {
                if initial {
                    assert_eq!(url.path(), "/-/v1/login");
                    return Ok(Response::Complete(start.to_vec()));
                }
                assert_eq!(url.path(), "/poll");
                polls += 1;
                if polls == 1 {
                    Ok(Response::Pending(0))
                } else {
                    Ok(Response::Complete(br#"{"token":"fixture"}"#.to_vec()))
                }
            },
            |url| assert_eq!(url.path(), "/challenge"),
        )
        .unwrap();
        assert_eq!(polls, 2);
        let saved = fs::read_to_string(&file).unwrap();
        assert!(saved.contains("//example.invalid/:_authToken=fixture"));
        assert!(saved.contains("@team:registry=https://example.invalid/"));
        assert!(!saved.contains("username"));
        assert!(
            login_web(
                &cfg,
                |_, initial| if initial {
                    Ok(Response::Complete(start.to_vec()))
                } else {
                    Err("failed".into())
                },
                |_| {}
            )
            .is_err()
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), saved);
        assert!(login_web(&cfg,|_,_|Ok(Response::Complete(br#"{"loginUrl":"https://example.invalid/challenge","doneUrl":"https://other.invalid/poll"}"#.to_vec())),|_|panic!()).is_err());
        assert_eq!(fs::read_to_string(file).unwrap(), saved);
    }
}

#[cfg(test)]
mod upstream {
    use super::*;
    use std::fs;
    fn fixture() -> (tempfile::TempDir, Config) {
        let d = tempfile::tempdir().unwrap();
        let env = BTreeMap::from([
            ("HOME".into(), d.path().display().to_string()),
            ("PREFIX".into(), d.path().display().to_string()),
        ]);
        let cfg = Config::load_from(d.path(), &env, &BTreeMap::new(), None).unwrap();
        (d, cfg)
    }
    #[test]
    fn usage() {
        assert!(
            login(&["unexpected".into()])
                .unwrap_err()
                .contains("mod login")
        );
    }
    #[test]
    fn web() {
        let (d, cfg) = fixture();
        let mut opened = false;
        login_web(&cfg,|url,initial|{
            assert_eq!(url.host_str(),Some("registry.npmjs.org"));
            if initial{
                assert_eq!(url.path(),"/-/v1/login");
                Ok(Response::Complete(br#"{"loginUrl":"https://www.npmjs.com/npm-cli-test/login/cli/00000000-0000-0000-0000-000000000000","doneUrl":"https://registry.npmjs.org/mock/poll"}"#.to_vec()))
            }else{
                assert_eq!(url.path(),"/mock/poll");
                Ok(Response::Complete(br#"{"token":"synthetic-placeholder"}"#.to_vec()))
            }
        },|url|{
            assert_eq!(url.path(),"/npm-cli-test/login/cli/00000000-0000-0000-0000-000000000000");
            opened=true;
        }).unwrap();
        assert!(opened);
        assert_eq!(
            fs::read_to_string(d.path().join(".npmrc")).unwrap().trim(),
            "//registry.npmjs.org/:_authToken=synthetic-placeholder"
        );
    }
    #[test]
    fn proxy_registry_keeps_canonical_poll_on_proxy() {
        let d = tempfile::tempdir().unwrap();
        let env = BTreeMap::from([
            ("HOME".into(), d.path().display().to_string()),
            ("PREFIX".into(), d.path().display().to_string()),
        ]);
        let proxy = "https://proxy.registry.example/";
        let cli = BTreeMap::from([("registry".into(), proxy.into())]);
        let cfg = Config::load_from(d.path(), &env, &cli, None).unwrap();
        let id = "00000000-0000-0000-0000-000000000000";
        let challenge = format!("{proxy}npm-cli-test/login/cli/{id}");
        let start = serde_json::json!({
            "loginUrl": challenge,
            "doneUrl": "https://registry.npmjs.org/npm-cli-test/done"
        });
        let mut requests = vec![];
        login_web(
            &cfg,
            |url, initial| {
                requests.push((initial, url.to_string()));
                if initial {
                    Ok(Response::Complete(start.to_string().into_bytes()))
                } else {
                    let response = br#"{"token":"npm_proxy-token"}"#;
                    Ok(Response::Complete(response.to_vec()))
                }
            },
            |url| assert_eq!(url.as_str(), challenge),
        )
        .unwrap();
        assert_eq!(
            requests,
            [
                (true, format!("{proxy}-/v1/login")),
                (false, format!("{proxy}npm-cli-test/done"))
            ]
        );
        let key = "//proxy.registry.example/:_authToken";
        let saved = fs::read_to_string(d.path().join(".npmrc")).unwrap();
        assert_eq!(saved.trim(), format!("{key}=npm_proxy-token"));
        let reloaded = Config::load_from(d.path(), &env, &cli, None).unwrap();
        assert_eq!(reloaded.get(key), Some("npm_proxy-token"));
        assert_eq!(reloaded.get("//registry.npmjs.org/:_authToken"), None);
    }

    #[test]
    fn proxy_poll_preserves_query_and_applies_path_prefix_once() {
        let registry = Url::parse("https://proxy.registry.example:8443/repo/").unwrap();
        for (input, expected) in [
            ("/done", "/repo/done"),
            ("/repo/done", "/repo/done"),
            ("/repo", "/repo"),
            ("/repository/done", "/repo/repository/done"),
        ] {
            let raw = format!("https://registry.npmjs.org{input}?id=a%2Fb");
            let url = poll_url(&registry, Url::parse(&raw).unwrap());
            assert_eq!(url.origin(), registry.origin());
            assert_eq!(url.path(), expected);
            assert_eq!(url.query(), Some("id=a%2Fb"));
        }
    }

    #[test]
    fn unavailable() {
        let (d, cfg) = fixture();
        let error = login_web(
            &cfg,
            |_, initial| {
                assert!(initial);
                Ok(Response::UnexpectedStatus(503))
            },
            |_| panic!(),
        )
        .unwrap_err();
        assert_eq!(error, "ELOGIN: registry login request failed with HTTP 503");
        assert!(!d.path().join(".npmrc").exists());
    }
}

#[cfg(test)]
mod legacy_tests;
