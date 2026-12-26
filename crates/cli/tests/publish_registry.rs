//! Registry PUT cases from libnpmpublish/test/publish.js. Isolated loopback only.
use serde_json::{Value, json};
use std::{
    fs,
    net::TcpListener,
    path::Path,
    process::{Command, Output},
};

fn invoke(root: &Path, registry: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_userconfig", root.join("user.npmrc"))
        .args(["publish", "--registry", registry])
        .args(args)
        .output()
        .unwrap()
}

#[path = "support/registry.rs"]
mod registry;

fn request(
    listener: TcpListener,
    status: &'static str,
) -> std::thread::JoinHandle<Vec<(String, Value)>> {
    registry::serve(
        listener,
        vec![
            ("404 Not Found", json!({})),
            (status, json!({"token":"fixture-secret"})),
        ],
    )
}

#[test]
fn scoped_put_contains_manifest_tarball_and_integrity() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("package.json"),json!({"name":"@demo/pkg","version":"1.2.3","description":"sample","patchedDependencies":{"a":"foo.patch"},"scripts":{"postpublish":"echo done > marker"}}).to_string()).unwrap();
    fs::write(root.join("foo.patch"), "excluded").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let registry = format!("http://{}/registry/", listener.local_addr().unwrap());
    let server = request(listener, "201 Created");
    let out = invoke(
        root,
        &registry,
        &["--json", "--access=restricted", "--tag", "next"],
    );
    assert!(out.status.success(), "{out:?}");
    assert!(root.join("marker").is_file());
    assert!(!root.join("demo-pkg-1.2.3.tgz").exists());
    let requests = server.join().unwrap();
    assert_eq!(requests[0].0, "GET /registry/@demo%2fpkg");
    let (head, body) = &requests[1];
    assert_eq!(head, "PUT /registry/@demo%2fpkg");
    assert_eq!(body["_id"], "@demo/pkg");
    assert_eq!(body["description"], "sample");
    assert_eq!(body["dist-tags"], json!({"next":"1.2.3"}));
    assert_eq!(body["access"], "restricted");
    let manifest = &body["versions"]["1.2.3"];
    assert!(manifest.get("patchedDependencies").is_none());
    assert_eq!(manifest["_id"], "@demo/pkg@1.2.3");
    let output: Value = serde_json::from_slice(&out.stdout).unwrap();
    let meta = &output["@demo/pkg"];
    assert_eq!(manifest["dist"]["integrity"], meta["integrity"]);
    assert_eq!(manifest["dist"]["shasum"], meta["shasum"]);
    assert_eq!(
        manifest["dist"]["tarball"],
        format!("{registry}@demo/pkg/-/@demo/pkg-1.2.3.tgz")
    );
    let attachment = &body["_attachments"]["@demo/pkg-1.2.3.tgz"];
    assert_eq!(attachment["length"], meta["size"]);
    assert!(attachment["data"].as_str().unwrap().starts_with("H4sI"));
    assert_eq!(meta["entryCount"], 1);
    assert!(!String::from_utf8_lossy(&out.stdout).contains("fixture-secret"));
}

#[test]
fn registry_failure_does_not_run_publish_hooks_or_log_response() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"fixture","version":"1.0.0","scripts":{"publish":"echo done > marker"}}"#,
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let registry = format!("http://{}/", listener.local_addr().unwrap());
    let server = request(listener, "409 Conflict");
    let out = invoke(root, &registry, &[]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("E409"), "{out:?}");
    assert!(!err.contains("fixture-secret"));
    assert!(!root.join("marker").exists());
    server.join().unwrap();
}

#[test]
fn invalid_registry_or_unsupported_mode_never_sends_credentials() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"fixture","version":"1.0.0"}"#,
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let host = listener.local_addr().unwrap();
    fs::write(
        root.join(".npmrc"),
        format!("//{host}/:_authToken=fixture-secret\n"),
    )
    .unwrap();
    for (url, flags) in [
        (format!("http://{host}/"), vec![]),
        (format!("http://{host}/?token=fixture-secret"), vec![]),
        (format!("http://user:fixture-secret@{host}/"), vec![]),
        (format!("http://{host}/"), vec!["--provenance"]),
        (format!("http://{host}/"), vec!["--offline"]),
    ] {
        let out = invoke(root, &url, &flags);
        assert!(!out.status.success(), "{out:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("fixture-secret"));
        assert!(out.stdout.is_empty());
    }
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn no_implicit_downgrade_or_duplicate_versions() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"example","version":"1.0.0"}"#,
    )
    .unwrap();
    for (prior, args, error) in [
        (
            json!({"1.0.0":{}}),
            vec!["--tag=next"],
            "previously published",
        ),
        (json!({"1.1.0":{},"1.4.0":{}}), vec![], "1.4.0"),
        (json!({"1.1.0":{}}), vec!["--tag=previous"], ""),
        (
            json!({"1.1.0":{"deprecated":"obsolete"},"2.0.0-beta.1":{}}),
            vec![],
            "",
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let mut replies = vec![("200 OK", json!({"name":"example","versions":prior}))];
        if error.is_empty() {
            replies.push(("201 Created", json!({})));
        }
        let server = registry::serve(listener, replies);
        let out = invoke(root, &url, &args);
        assert_eq!(out.status.success(), error.is_empty(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(error),
            "{out:?}"
        );
        let requests = server.join().unwrap();
        assert_eq!(requests[0].0, "GET /example");
        if error.is_empty() {
            assert_eq!(requests[1].0, "PUT /example");
        }
    }
}

#[test]
fn reject_http_otp_and_malformed_dry_run_before_upload() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"example","version":"1.0.0"}"#,
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    for args in [
        vec!["--otp", "123456"],
        vec!["--otp=123456"],
        vec!["--global-ignore-file", "--dry-run"],
    ] {
        let out = invoke(root, &url, &args);
        assert!(!out.status.success(), "{out:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("123456"));
    }
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn publish_tarball_preserves_bytes_without_running_scripts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = root.join("package.json");
    fs::write(&manifest,r#"{"name":"archive","version":"1.2.3","scripts":{"prepublishOnly":"exit 12","prepare":"exit 13","publish":"exit 14","postpublish":"exit 15"}}"#).unwrap();
    let pack = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["pack", "--ignore-scripts", "--json"])
        .output()
        .unwrap();
    assert!(pack.status.success(), "{pack:?}");
    let details: Value = serde_json::from_slice(&pack.stdout).unwrap();
    fs::remove_file(&manifest).unwrap();
    let filename = "archive-1.2.3.tgz";
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/npm/", listener.local_addr().unwrap());
    let server = request(listener, "201 Created");
    let out = invoke(root, &url, &[filename, "--json"]);
    assert!(out.status.success(), "{out:?}");
    let req = server.join().unwrap();
    assert_eq!(req[0].0, "GET /npm/archive");
    assert_eq!(req[1].0, "PUT /npm/archive");
    let dist = &req[1].1["versions"]["1.2.3"]["dist"];
    assert_eq!(dist["integrity"], details["archive"]["integrity"]);
    assert_eq!(dist["shasum"], details["archive"]["shasum"]);
    assert_eq!(
        req[1].1["_attachments"][filename]["length"],
        fs::metadata(root.join(filename)).unwrap().len()
    );
}
