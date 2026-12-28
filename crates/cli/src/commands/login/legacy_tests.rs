//! npm/cli test/lib/commands/login.js:45,69,91,156. The provider is
//! injected and returns synthetic data. No terminal or network is used.
use super::*;
use std::fs;

fn exercise(scoped: bool, custom: bool, web: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    fs::create_dir(&project).unwrap();
    let home = tmp.path().display().to_string();
    let env = BTreeMap::from([("HOME".into(), home.clone()), ("PREFIX".into(), home)]);
    let mode = if web { "web" } else { "legacy" };
    let mut cli = BTreeMap::from([("auth-type".into(), mode.into())]);
    if scoped {
        cli.insert("scope".into(), "@npmcli".into());
    }
    let registry = if custom {
        "https://diff-registry.npmjs.org"
    } else {
        "https://registry.npmjs.org/"
    };
    let prefix = nerf_dart(registry).unwrap();
    let token_key = format!("{prefix}:_authToken");
    let email_key = format!("{prefix}:email");
    let file = tmp.path().join(".npmrc");
    let original = if custom {
        format!("@npmcli:registry={registry}\n")
    } else if scoped || web {
        String::new()
    } else {
        format!("{token_key}=old\n{email_key}=user@example.invalid\n")
    };
    fs::write(&file, &original).unwrap();
    let load = || Config::load_from(&project, &env, &cli, None).unwrap();
    let cfg = load();
    let mut web_requests = 0;
    let mut exchanges = 0;
    login_with(
        &cfg,
        |url, initial| {
            assert!(web && initial);
            assert_eq!(url.path(), "/-/v1/login");
            web_requests += 1;
            Ok(Response::UnexpectedStatus(404))
        },
        |_| panic!("no browser challenge"),
        Some(&mut |url| {
            assert_eq!(url, &Url::parse(registry).unwrap());
            assert_eq!(fs::read_to_string(&file).unwrap(), original);
            exchanges += 1;
            Ok("fixture-token".into())
        }),
    )
    .unwrap();
    assert_eq!(web_requests, usize::from(web));
    assert_eq!(exchanges, 1);
    let saved = load();
    assert_eq!(saved.get(&token_key), Some("fixture-token"));
    let mut expected = vec![format!("{token_key}=fixture-token")];
    if scoped {
        assert_eq!(saved.get("@npmcli:registry"), Some(registry));
        expected.push(format!("@npmcli:registry={registry}"));
    } else if !web {
        expected.push(format!("{email_key}=user@example.invalid"));
    }
    let text = fs::read_to_string(file).unwrap();
    let mut actual: Vec<_> = text.lines().filter(|line| !line.is_empty()).collect();
    actual.sort();
    expected.sort();
    assert_eq!(actual, expected);
}

#[test]
fn basic_login() {
    exercise(false, false, false);
}

#[test]
fn scoped_default() {
    exercise(true, false, false);
}

#[test]
fn scoped_custom() {
    exercise(true, true, false);
}

#[test]
fn web_not_supported() {
    exercise(false, false, true);
}
