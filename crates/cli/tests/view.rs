//! Field shapes from npm/cli test/lib/commands/view.js and protected config cases.
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Output},
};
fn invoke(d: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
    for key in std::env::vars_os().map(|(k, _)| k) {
        if key
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            command.env_remove(key);
        }
    }
    command
        .current_dir(d)
        .env("HOME", d)
        .env("PREFIX", d)
        .env("npm_config_cache", d.join("cache"))
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn config_get() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    fs::write(d.join(".npmrc"),"registry=https://registry.example/\noffline=true\n//registry.example/:_authToken=secret\nproxy=https://user:secret@example.org/\n").unwrap();
    let out = invoke(d, &["config", "get", "registry", "offline", "nosuch"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "registry=https://registry.example/\noffline=true\nnosuch=undefined\n"
    );
    for key in [
        "_authToken",
        "//registry.example/:_authToken",
        "email",
        "username",
        "proxy",
    ] {
        let out = invoke(d, &["config", "get", "registry", key]);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(!err.contains("secret"));
        assert!(err.contains("protected"), "{err}");
    }
}
#[test]
fn view_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let registry = format!("http://{}/", listener.local_addr().unwrap());
    fs::write(d.join(".npmrc"), format!("registry={registry}")).unwrap();
    fs::write(d.join("package.json"), r#"{"name":"purple"}"#).unwrap();
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0; 4096];
        let mut read = 0;
        while !buffer[..read].ends_with(b"\r\n\r\n") {
            let n = stream.read(&mut buffer[read..]).unwrap();
            assert_ne!(n, 0);
            read += n;
        }
        assert!(buffer.starts_with(b"GET /purple "));
        let body=json!({"name":"purple","dist-tags":{"latest":"1.0.0"},"versions":{
          "1.0.0":{"name":"purple","version":"1.0.0","metadata":{"release":{"stable":true},"channels":["latest","next"],"empty":[]},"items":[{"tags":["one","two"]}]},
          "1.0.1":{"name":"purple","version":"1.0.1","metadata":{"channels":["next"]}},
          "invalid":{"version":"invalid"}}}).to_string();
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
    });
    let out = invoke(d, &["view", ".", "version"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"1.0.0\n");
    worker.join().unwrap();
    let cases: &[(&[&str], Value)] = &[
        (&["purple@1.0.0", "metadata.release.stable"], json!([true])),
        (
            &["purple@1.0.0", "metadata.release"],
            json!([{"stable":true}]),
        ),
        (&["purple@1.0.0", "metadata.empty"], json!([])),
        (&["purple@1.0.1", "metadata.channels"], json!(["next"])),
        (
            &["purple@1.0.0", "metadata.channels"],
            json!(["latest", "next"]),
        ),
        (
            &["purple@1.0.0", "metadata[channels]"],
            json!(["latest", "next"]),
        ),
        (&["purple@1.0.0", "metadata.channels[0]"], json!(["latest"])),
        (&["purple@1.0.0", "items.tags"], json!(["one", "two"])),
        (
            &["purple@1.0.0", "metadata.channels", "metadata.release"],
            json!([{"metadata.channels":["latest","next"],"metadata.release":{"stable":true}}]),
        ),
        (
            &["purple@1.0.0", "metadata.channels", "missing"],
            json!(["latest", "next"]),
        ),
        (
            &["purple@^1", "metadata.channels"],
            json!([["latest", "next"], ["next"]]),
        ),
        (&["purple@^1", "items"], json!([{"tags":["one","two"]}])),
        (&["purple", "versions"], json!(["1.0.0", "1.0.1"])),
        (&["purple", "dist-tags.latest"], json!(["1.0.0"])),
    ];
    for (args, expected) in cases {
        let mut all = vec!["view", "--offline", "--json"];
        all.extend_from_slice(args);
        let out = invoke(d, &all);
        assert!(out.status.success(), "{all:?} {out:?}");
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap(),
            *expected,
            "{all:?}"
        );
    }
    let out = invoke(d, &["view", "--offline", "purple@2", "version"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("E404"));
}
