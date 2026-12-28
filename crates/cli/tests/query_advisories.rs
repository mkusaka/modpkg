//! Exercise query advisory lookups against a disposable loopback registry.
#[path = "support/registry.rs"]
mod loopback;

use serde_json::{Value, json};
use std::{
    fs,
    io::ErrorKind,
    net::TcpListener,
    process::{Command, Output},
};

fn query(listener: &TcpListener, offline: bool) -> Output {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = json!({
        "name": "private-root",
        "version": "1.0.0",
        "private": true,
        "dependencies": {"foo": "1.0.0", "private-dep": "1.0.0"}
    });
    let lock = json!({
        "lockfileVersion": 3,
        "packages": {
            "": project,
            "node_modules/foo": {"name": "foo", "version": "1.0.0"},
            "node_modules/private-dep": {
                "name": "private-dep", "version": "1.0.0", "private": true
            }
        }
    });
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    fs::write(root.join(".npmrc"), "fetch-timeout=2000\nfetch-retries=0\n").unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    cmd.env_clear();
    // Winsock needs the system directory to locate its providers.
    #[cfg(windows)]
    for key in ["SystemRoot", "WINDIR", "TEMP", "TMP", "PATH"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.current_dir(root)
        .env("NO_PROXY", "127.0.0.1")
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("PREFIX", root)
        .env("npm_config_cache", root.join("cache"))
        .args([
            "query",
            ":vuln([severity=high])",
            "--package-lock-only",
            "--registry",
        ])
        .arg(format!("http://{}/", listener.local_addr().unwrap()));
    if offline {
        cmd.arg("--offline");
    }
    let out = cmd.output().unwrap();
    let after = fs::read_to_string(root.join("package-lock.json")).unwrap();
    assert_eq!(after, lock.to_string());
    out
}

fn online(reply: Value) -> Vec<Value> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = loopback::serve(listener.try_clone().unwrap(), vec![("200 OK", reply)]);
    let out = query(&listener, false);
    assert!(out.status.success(), "{out:?}");
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].0, "POST /-/npm/v1/security/advisories/bulk");
    assert_eq!(requests[0].1, json!({"foo": ["1.0.0"]}));
    serde_json::from_slice(&out.stdout).unwrap()
}

fn advisory(severity: &str) -> Value {
    json!({"foo": [{
        "id": 1,
        "title": "Synthetic advisory",
        "severity": severity,
        "vulnerable_versions": "1.0.0"
    }]})
}

#[test]
fn bulk_query_excludes_private_packages_and_root() {
    let items = online(advisory("high"));
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["name"], "foo");
    assert_eq!(items[0]["version"], "1.0.0");
    assert_eq!(items[0]["location"], "node_modules/foo");
    assert_eq!(
        items[0]["queryContext"]["advisories"],
        advisory("high")["foo"]
    );
}

#[test]
fn no_matching_advisories() {
    assert!(online(advisory("low")).is_empty());
    assert!(online(json!({})).is_empty());
}

#[test]
fn offline_query_never_connects() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let out = query(&listener, true);
    assert!(!out.status.success(), "{out:?}");
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("ENOTCACHED"), "{out:?}");
    listener.set_nonblocking(true).unwrap();
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}
