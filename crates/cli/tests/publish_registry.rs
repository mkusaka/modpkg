//! Registry PUT cases from libnpmpublish/test/publish.js. Isolated loopback only.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Output},
    thread,
    time::{Duration, Instant},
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

fn request(listener: TcpListener, status: &'static str) -> thread::JoinHandle<(String, Value)> {
    thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        let stream = loop {
            if let Ok((stream, _)) = listener.accept() {
                stream.set_nonblocking(false).unwrap();
                break stream;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for local publish"
            );
            thread::sleep(Duration::from_millis(5));
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut reader = BufReader::new(stream);
        let mut head = String::new();
        reader.read_line(&mut head).unwrap();
        let mut length = None;
        loop {
            let mut line = String::new();
            assert!(reader.read_line(&mut line).unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            let line = line.to_ascii_lowercase();
            assert!(!line.starts_with("authorization:"));
            if let Some(value) = line.strip_prefix("content-length:") {
                length = Some(value.trim().parse::<usize>().unwrap())
            }
        }
        let mut bytes = vec![0; length.unwrap()];
        reader.read_exact(&mut bytes).unwrap();
        let body = r#"{"token":"fixture-secret"}"#;
        write!(
            reader.get_mut(),
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        (head, serde_json::from_slice(&bytes).unwrap())
    })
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
    let (head, body) = server.join().unwrap();
    assert_eq!(head.trim(), "PUT /registry/@demo%2fpkg HTTP/1.1");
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
