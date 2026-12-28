//! npm/cli lib/commands/whoami.js and lib/utils/get-identity.js.
use modpkg_npm_registry_fetch::{basic_username, get_with_config, public_metadata};
use serde_json::Value;
pub fn whoami(args: &[String], json: bool) -> Result<(), String> {
    let cfg = super::ping::registry_options(args)?;
    println!("{}", display(identity(&cfg)?, json));
    Ok(())
}

pub(super) fn identity(cfg: &modpkg_config::Config) -> Result<String, String> {
    identity_with(cfg, get_with_config)
}

fn display(username: String, json: bool) -> String {
    if json {
        Value::String(username).to_string()
    } else {
        username
    }
}

pub(super) fn identity_with(
    cfg: &modpkg_config::Config,
    fetch: impl FnOnce(&str, &modpkg_config::Config) -> std::io::Result<Vec<u8>>,
) -> Result<String, String> {
    let url = super::ping::endpoint(cfg.get("registry").ok_or("Invalid registry")?, "-/whoami")?;
    let raw = url.as_str();
    let no_auth = "ENEEDAUTH: This command requires you to be logged in.";
    let username = if let Some(user) = basic_username(raw, cfg).map_err(|e| e.to_string())? {
        user
    } else {
        if public_metadata(raw, cfg).map_err(|e| e.to_string())? {
            return Err(no_auth.into());
        }
        let bytes = fetch(raw, cfg).map_err(|e| e.to_string())?;
        let response: Value =
            serde_json::from_slice(&bytes).map_err(|_| "EJSONPARSE: invalid identity response")?;
        response["username"].as_str().ok_or(no_auth)?.to_string()
    };
    if username.chars().any(char::is_control) {
        return Err("invalid registry username".into());
    }
    Ok(username)
}

// npm/cli test/lib/commands/whoami.js. Inject the HTTP response so the
// registry token is never transmitted and the HTTPS requirement stays intact.
#[cfg(test)]
mod tests {
    use super::*;
    fn request(body: &str) -> Result<String, String> {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = modpkg_config::Config::load_from(
            tmp.path(),
            &Default::default(),
            &[
                ("registry".into(), "https://registry.invalid/".into()),
                ("//registry.invalid/:_authToken".into(), "test-only".into()),
                (
                    "userconfig".into(),
                    tmp.path().join("user.npmrc").display().to_string(),
                ),
            ]
            .into(),
            None,
        )
        .unwrap();
        let mut called = false;
        let response = identity_with(&cfg, |url, _| {
            assert_eq!(url, "https://registry.invalid/-/whoami");
            called = true;
            Ok(body.as_bytes().to_owned())
        });
        assert!(called);
        response
    }
    // npm/cli@7acc37758c66bd6c7fb04d80e21b61c2e886a71a lib/npm.js
    #[test]
    fn rejects_workspace_selection_before_identity_lookup() {
        for args in [
            vec!["--workspaces".into()],
            vec!["--workspace".into(), "foo".into()],
        ] {
            assert_eq!(
                whoami(&args, false).unwrap_err(),
                "ENOWORKSPACES: This command does not support workspaces."
            );
        }
    }

    #[test]
    fn username() {
        let user = request(r#"{"username":"foo"}"#).unwrap();
        assert_eq!(display(user.clone(), false), "foo");
        assert_eq!(display(user, true), r#""foo""#);
    }
    // npm/cli test/lib/commands/whoami.js:38
    #[test]
    fn username_using_mtls() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user.npmrc");
        let dir = tmp.path().to_string_lossy().replace('\\', "/");
        let scope = "//registry.invalid/";
        let pair = format!("{scope}:certfile={dir}/some.cert\n{scope}:keyfile={dir}/some.key\n");
        std::fs::write(&user, &pair).unwrap();
        let load = |registry: &str| {
            let cli = [
                ("registry".into(), registry.into()),
                ("userconfig".into(), user.display().to_string()),
            ];
            modpkg_config::Config::load_from(tmp.path(), &Default::default(), &cli.into(), None)
                .unwrap()
        };
        let registry = "https://registry.invalid/";
        let cfg = load(registry);
        let username = identity_with(&cfg, |url, _| {
            assert_eq!(url, "https://registry.invalid/-/whoami");
            Ok(br#"{"username":"foo"}"#.to_vec())
        })
        .unwrap();
        assert_eq!(display(username, false), "foo");

        let denied = |registry: &str| {
            let cfg = load(registry);
            let err = identity_with(&cfg, |_, _| panic!("unexpected request")).unwrap_err();
            assert!(err.starts_with("ENEEDAUTH"));
        };
        denied("http://registry.invalid/");
        denied("https://other.invalid/");
        denied("https://registry.invalid/other/");
        std::fs::write(tmp.path().join(".npmrc"), pair).unwrap();
        denied(registry);
    }

    #[test]
    fn non_string() {
        assert!(
            request(r#"{"username":null}"#)
                .unwrap_err()
                .starts_with("ENEEDAUTH")
        );
    }
}
