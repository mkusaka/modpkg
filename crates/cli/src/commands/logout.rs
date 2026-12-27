//! Port of npm/cli lib/commands/logout.js. Credentials are removed only after
//! successful revocation, and only in the configuration layer they came from.
use modpkg_config::{Config, Source, nerf_dart};
use std::collections::BTreeMap;
use url::Url;

pub(super) fn registry(cfg: &Config) -> Result<(Url, Option<String>), String> {
    let scope = cfg
        .get("scope")
        .filter(|s| !s.is_empty())
        .map(|raw| {
            let (name, team) = super::access::entity(raw)?;
            if team.is_some() {
                return Err("invalid registry scope".to_string());
            }
            Ok(format!("@{name}:registry"))
        })
        .transpose()?;
    let key = scope
        .as_deref()
        .filter(|s| cfg.get(s).is_some() && cfg.source("registry") != Some(Source::Cli))
        .unwrap_or("registry");
    if cfg.source(key) == Some(Source::Project) {
        return Err(
            "EREGISTRY: specify --registry to use a project registry for authentication".into(),
        );
    }
    let url = super::ping::endpoint(cfg.get(key).ok_or("invalid registry")?, "")?;
    if url.scheme() != "https" {
        return Err("Registry authentication requires HTTPS".into());
    }
    Ok((url, scope))
}

fn clear(cfg: &Config, revoke: impl FnOnce(&Url) -> Result<(), String>) -> Result<String, String> {
    let (registry, scope) = registry(cfg)?;
    // An endpoint path may contain private registry routing information.
    let origin = format!("{}/", registry.origin().ascii_serialization());
    let prefix = nerf_dart(registry.as_str()).map_err(|_| "invalid registry")?;
    let read = |field: &str| {
        cfg.get(&format!("{prefix}:{field}"))
            .filter(|v| !v.is_empty())
    };
    let field = if read("_authToken").is_some() {
        "_authToken"
    } else if read("_auth").is_some() {
        "_auth"
    } else if read("username").is_some() && read("_password").is_some() {
        "username"
    } else {
        return Err(format!(
            "ENEEDAUTH: not logged in to {origin}, so can't log out!"
        ));
    };
    let key = format!("{prefix}:{field}");
    let level = cfg.source(&key).ok_or("ENEEDAUTH")?;
    if !matches!(level, Source::User | Source::Project | Source::Global)
        || cfg.interpolated(&key)
        || field == "username" && cfg.source(&format!("{prefix}:_password")) != Some(level)
    {
        return Err("EAUTH: externally managed credentials must be removed at their source".into());
    }
    let mut changes = BTreeMap::new();
    for field in [
        "_authToken",
        "_auth",
        "username",
        "_password",
        "email",
        "certfile",
        "keyfile",
    ] {
        changes.insert(format!("{prefix}:{field}"), String::new());
    }
    if let Some(scope) = scope
        && cfg.source(&scope) == Some(level)
        && cfg
            .get(&scope)
            .and_then(|v| super::ping::endpoint(v, "").ok())
            .as_ref()
            == Some(&registry)
    {
        changes.insert(scope, String::new());
    }
    if let Some(token) = read("_authToken") {
        if token.chars().any(char::is_control) || matches!(token, "." | "..") {
            return Err("invalid registry credentials".into());
        }
        let encoded = url::form_urlencoded::byte_serialize(token.as_bytes())
            .collect::<String>()
            .replace('+', "%20");
        let endpoint =
            super::ping::endpoint(registry.as_str(), &format!("-/user/token/{encoded}"))?;
        revoke(&endpoint)?;
    }
    cfg.save(level, &changes).map_err(|e| e.to_string())?;
    let kind = if field == "_authToken" {
        "token"
    } else {
        "user credentials"
    };
    Ok(format!("logout clearing {kind} for {origin}"))
}
pub fn logout(args: &[String]) -> Result<(), String> {
    let (cfg, fields) = super::config::parse_options(args)?;
    if !fields.is_empty() {
        return Err("EUSAGE: mod logout [--scope scope] [--registry url]".into());
    }
    let message = clear(&cfg, |url| {
        modpkg_npm_registry_fetch::delete(url.as_str(), &cfg)
            .map(|_| ())
            .map_err(|_| "ELOGOUT: token revocation failed".into())
    })?;
    if matches!(cfg.get("loglevel"), Some("verbose" | "silly")) {
        eprintln!("mod verbose {message}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn mock_revocation_and_rollback() {
        let d = tempfile::tempdir().unwrap();
        let project = d.path().join("project");
        fs::create_dir(&project).unwrap();
        let user = d.path().join(".npmrc");
        let original = "fund=true\n//registry.example/:_authToken=fixture\n@scope:registry=https://other.example/\n//other.example/:_authToken=@fixture/\n";
        fs::write(&user, original).unwrap();
        let env = BTreeMap::from([
            ("HOME".into(), d.path().display().to_string()),
            ("PREFIX".into(), d.path().display().to_string()),
        ]);
        let cli = BTreeMap::from([("scope".into(), "@scope".into())]);
        let cfg = Config::load_from(&project, &env, &cli, None).unwrap();
        assert!(clear(&cfg, |_| Err("network failure".into())).is_err());
        assert_eq!(fs::read_to_string(&user).unwrap(), original);
        clear(&cfg, |url| {
            assert_eq!(url.host_str(), Some("other.example"));
            assert!(url.path().ends_with("/-/user/token/%40fixture%2F"));
            Ok(())
        })
        .unwrap();
        assert_eq!(
            fs::read_to_string(user).unwrap(),
            "fund=true\n//registry.example/:_authToken=fixture\n"
        );
    }
    #[test]
    fn project_credentials_and_basic_auth() {
        let d = tempfile::tempdir().unwrap();
        let project = d.path().join("project");
        fs::create_dir(&project).unwrap();
        let user = d.path().join(".npmrc");
        let file = project.join(".npmrc");
        let original =
            "//example.invalid/:username=foo\n//example.invalid/:_password=YmFy\nfund=true\n";
        fs::write(&user, original).unwrap();
        fs::write(&file, "//example.invalid/:_authToken=fixture\nfund=true\n").unwrap();
        let env = BTreeMap::from([
            ("HOME".into(), d.path().display().to_string()),
            ("PREFIX".into(), d.path().display().to_string()),
        ]);
        let cli = BTreeMap::from([("registry".into(), "https://example.invalid/".into())]);
        let load = || Config::load_from(&project, &env, &cli, None).unwrap();
        clear(&load(), |_| Ok(())).unwrap();
        assert_eq!(fs::read_to_string(&user).unwrap(), original);
        assert_eq!(fs::read_to_string(file).unwrap(), "fund=true\n");
        clear(&load(), |_| panic!("basic credentials are removed locally")).unwrap();
        assert_eq!(fs::read_to_string(user).unwrap(), "fund=true\n");
        assert!(
            clear(&load(), |_| panic!())
                .unwrap_err()
                .contains("ENEEDAUTH")
        );
    }
}

// npm/cli test/lib/commands/logout.js. Capture a synthetic revocation in memory.
#[cfg(test)]
mod upstream {
    use super::*;
    use std::fs;
    const REG: &str = "//registry.npmjs.org/:_authToken=@foo/\n";
    fn run(
        user: &str,
        project: &str,
        scoped: bool,
        path: Option<&str>,
    ) -> (Result<String, String>, String, String) {
        let d = tempfile::tempdir().unwrap();
        let cwd = d.path().join("project");
        fs::create_dir(&cwd).unwrap();
        let user_file = d.path().join(".npmrc");
        let project_file = cwd.join(".npmrc");
        fs::write(&user_file, user).unwrap();
        fs::write(&project_file, project).unwrap();
        let env = BTreeMap::from([
            ("HOME".into(), d.path().display().to_string()),
            ("PREFIX".into(), d.path().display().to_string()),
        ]);
        let mut cli = BTreeMap::new();
        if scoped {
            cli.insert("scope".into(), "@myscope".into());
        }
        let config = Config::load_from(&cwd, &env, &cli, None).unwrap();
        let mut called = false;
        let result = clear(&config, |url| {
            assert_eq!(Some(url.path()), path);
            called = true;
            Ok(())
        });
        assert_eq!(called, path.is_some());
        (
            result,
            fs::read_to_string(user_file).unwrap(),
            fs::read_to_string(project_file).unwrap(),
        )
    }
    #[test]
    fn user_token() {
        for scoped in [false, true] {
            let (result, user, _) = run(
                &format!("{REG}fund=true\n"),
                "",
                scoped,
                Some("/-/user/token/%40foo%2F"),
            );
            assert_eq!(
                result.unwrap(),
                "logout clearing token for https://registry.npmjs.org/"
            );
            assert_eq!(user.trim(), "fund=true");
        }
    }
    #[test]
    fn scoped_registry() {
        let (result, user, _) = run(
            &format!(
                "//diff-registry.npmjs.com/:_authToken=@bar/\n{REG}@myscope:registry=https://diff-registry.npmjs.com/\n"
            ),
            "",
            true,
            Some("/-/user/token/%40bar%2F"),
        );
        assert_eq!(
            result.unwrap(),
            "logout clearing token for https://diff-registry.npmjs.com/"
        );
        assert_eq!(user.trim(), REG.trim());
    }
    #[test]
    fn basic() {
        let (result, user, _) = run(
            "//registry.npmjs.org/:username=foo\n//registry.npmjs.org/:_password=bar\nfund=true\n",
            "",
            false,
            None,
        );
        assert_eq!(
            result.unwrap(),
            "logout clearing user credentials for https://registry.npmjs.org/"
        );
        assert_eq!(user.trim(), "fund=true");
    }
    #[test]
    fn missing() {
        assert_eq!(
            run("", "", false, None).0.unwrap_err(),
            "ENEEDAUTH: not logged in to https://registry.npmjs.org/, so can't log out!"
        );
    }
    #[test]
    fn project_token() {
        let original = format!("{REG}fund=true\n");
        let (result, user, project) = run(
            &original,
            "//registry.npmjs.org/:_authToken=@bar/\nfund=true\n",
            false,
            Some("/-/user/token/%40bar%2F"),
        );
        assert_eq!(
            result.unwrap(),
            "logout clearing token for https://registry.npmjs.org/"
        );
        assert_eq!(user, original);
        assert_eq!(project.trim(), "fund=true");
    }
}
