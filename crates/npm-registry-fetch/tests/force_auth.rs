//! npm-registry-fetch test/auth.js:87,136,378,406 with synthetic loopback identities.
#![cfg(target_os = "linux")]

use modpkg_config::Config;
use modpkg_npm_registry_fetch::{ForceAuth, get_with_force_auth};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
};

fn start(case: &str) -> (Child, PathBuf, String) {
    let mut fixture = Command::new("python3")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["../../tools/identity-mtls.py", case])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(fixture.stdout.take().unwrap()).lines();
    let root = PathBuf::from(lines.next().unwrap().unwrap());
    let url = lines.next().unwrap().unwrap();
    assert!(root.is_absolute());
    assert!(url.starts_with("https://127.0.0.1:"));
    (fixture, root, url)
}

fn exercise(case: &str) {
    let (mut fixture, root, _) = start(case);
    let user = root.join("user.npmrc");
    let cli = [("userconfig".into(), user.display().to_string())];
    let config = Config::load_from(&root, &Default::default(), &cli.into(), None).unwrap();
    let registry = config.get("registry").unwrap();
    assert!(registry.starts_with("https://127.0.0.1:"));
    let cert = root.join("client.pem");
    let key = root.join("client.key");
    let forced = if case == "force-token" {
        ForceAuth {
            token: Some("cafebad"),
            ..Default::default()
        }
    } else {
        ForceAuth {
            username: Some("user"),
            password: Some("cGFzcw=="),
            certificate: Some((&cert, &key)),
            ..Default::default()
        }
    };
    let response = get_with_force_auth(registry, "hello", &config, forced).unwrap();
    assert_eq!(response, br#""success""#);
    assert!(fixture.wait().unwrap().success());
    let ordinary = modpkg_npm_registry_fetch::get_auth(registry, &config).unwrap();
    assert_eq!(ordinary.unwrap(), "Bearer c0ffee");
}

#[test]
fn explicit_basic_replaces_scoped_token_and_certificate() {
    exercise("force-basic");
}

#[test]
fn explicit_token_replaces_scoped_token() {
    exercise("force-token");
}

#[test]
fn always_auth_absolute_url_uses_its_own_token() {
    let (mut fixture, root, url) = start("always-auth");
    let user = root.join("user.npmrc");
    let cli = [("userconfig".into(), user.display().to_string())];
    let config = Config::load_from(&root, &Default::default(), &cli.into(), None).unwrap();
    let registry = config.get("registry").unwrap();
    let ordinary = modpkg_npm_registry_fetch::get_auth(registry, &config).unwrap();
    assert_eq!(ordinary.unwrap(), "Bearer c0ffee");
    let uri = format!("{url}hello");
    let response = modpkg_npm_registry_fetch::get_with_config(&uri, &config).unwrap();
    assert_eq!(response, br#""success""#);
    assert!(fixture.wait().unwrap().success());
}

#[test]
fn scope_with_or_without_at_uses_same_token() {
    let (mut fixture, root, url) = start("scope-auth");
    let user = root.join("user.npmrc");
    for scope in ["@myscope", "myscope"] {
        let cli = [
            ("userconfig".into(), user.display().to_string()),
            ("registry".into(), "https://registry.example/".into()),
            ("scope".into(), scope.into()),
            ("@myscope:registry".into(), url.clone()),
        ];
        let config = Config::load_from(&root, &Default::default(), &cli.into(), None).unwrap();
        let uri =
            modpkg_npm_registry_fetch::request_url("/hello", Some("pkg"), &config, &[]).unwrap();
        assert_eq!(uri.as_str(), format!("{url}hello"));
        let (response, cacheable) =
            modpkg_npm_registry_fetch::get_with_cacheability(uri.as_str(), &config).unwrap();
        assert!(!cacheable);
        assert_eq!(response, br#""success""#);
    }
    assert!(fixture.wait().unwrap().success());
}
