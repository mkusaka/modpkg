//! npm-registry-fetch test/auth.js:87,136 with synthetic loopback identities.
#![cfg(target_os = "linux")]

use modpkg_config::Config;
use modpkg_npm_registry_fetch::{ForceAuth, get_with_force_auth};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Command, Stdio},
};

fn exercise(case: &str) {
    let mut fixture = Command::new("python3")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["../../tools/identity-mtls.py", case])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut path = String::new();
    BufReader::new(fixture.stdout.take().unwrap())
        .read_line(&mut path)
        .unwrap();
    let root = PathBuf::from(path.trim_end());
    assert!(root.is_absolute());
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
