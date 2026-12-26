//! npm/cli lib/commands/login.js and npm-profile web login, without legacy
//! password collection. Show only the browser challenge, never the poll URL.
use modpkg_config::{Config, Source, nerf_dart};
use modpkg_npm_registry_fetch::web_login::{self, Response};
use serde_json::Value;
use std::{collections::BTreeMap, time::Duration};
use url::Url;

fn login_web(
    cfg: &Config,
    mut request: impl FnMut(&Url, bool) -> Result<Response, String>,
    open: impl FnOnce(&Url),
) -> Result<(), String> {
    let invalid = "ELOGIN: invalid web login response";
    let (registry, scope) = super::logout::registry(cfg)?;
    let url = super::ping::endpoint(registry.as_str(), "-/v1/login")?;
    let Response::Complete(bytes) = request(&url, true)? else {
        return Err(invalid.into());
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
    let done = link("doneUrl")?;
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
            Response::Pending(seconds) => std::thread::sleep(Duration::from_secs(seconds)),
            Response::Complete(bytes) => {
                let mut result: Value = serde_json::from_slice(&bytes).map_err(|_| invalid)?;
                let Value::String(token) = result.get_mut("token").ok_or(invalid)?.take() else {
                    return Err(invalid.into());
                };
                if token.is_empty()
                    || !token
                        .bytes()
                        .all(|c| c.is_ascii_graphic() && !matches!(c, b'$' | b'"' | b'\'' | b'\\'))
                {
                    return Err(invalid.into());
                }
                break token;
            }
        }
    };
    let prefix = nerf_dart(registry.as_str()).map_err(|_| "invalid registry")?;
    let mut changes = BTreeMap::from([(format!("{prefix}:_authToken"), token)]);
    for key in ["_auth", "username", "_password", "always-auth"] {
        changes.insert(format!("{prefix}:{key}"), String::new());
    }
    changes.insert("_token".into(), String::new());
    if let Some(scope) = scope {
        changes.insert(scope, registry.to_string());
    }
    cfg.save(Source::User, &changes).map_err(|e| e.to_string())
}
pub fn login(args: &[String]) -> Result<(), String> {
    let (cfg, fields) = super::config::parse_options(args)?;
    if !fields.is_empty() || cfg.get("auth-type").is_some_and(|s| s != "web") {
        return Err("EUSAGE: mod login [--auth-type=web] [--scope scope] [--registry url]".into());
    }
    login_web(
        &cfg,
        |url, start| {
            web_login::request(url.as_str(), &cfg, start)
                .map_err(|_| "ELOGIN: registry login request failed".into())
        },
        |url| eprintln!("Log in at {url}"),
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
