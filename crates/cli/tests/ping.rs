//! npm/cli test/lib/commands/ping.js
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    process::Command,
};

fn ping(body: &str, json_mode: bool) {
    ping_with_args(body, json_mode, &[]);
}

fn ping_with_args(body: &str, json_mode: bool, args: &[&str]) {
    let tmp = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let reg = format!("http://{}/", listener.local_addr().unwrap());
    let details = body != "{}";
    let body = body.to_owned();
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&stream);
        let mut first = String::new();
        reader.read_line(&mut first).unwrap();
        assert_eq!(first, "GET /-/ping HTTP/1.1\r\n");
        for line in reader.lines() {
            if line.unwrap().is_empty() {
                break;
            }
        }
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    cmd.current_dir(tmp.path())
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .arg("ping")
        .args(args)
        .args(["--registry", &reg, "--fetch-retries=0"]);
    if json_mode {
        cmd.arg("--json");
    }
    let out = cmd.output().unwrap();
    assert!(out.status.success(), "{out:?}");
    worker.join().unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    let mut lines = err.lines();
    assert_eq!(lines.next().unwrap(), format!("mod notice PING {reg}"));
    lines
        .next()
        .unwrap()
        .strip_prefix("mod notice PONG ")
        .unwrap()
        .strip_suffix("ms")
        .unwrap()
        .parse::<u64>()
        .unwrap();
    if json_mode {
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["registry"], reg);
        assert!(doc["time"].is_number());
        assert_eq!(doc["details"], json!({}));
    } else {
        assert!(out.stdout.is_empty());
        if !details {
            assert_eq!(lines.next(), None);
        } else {
            assert_eq!(
                lines.collect::<Vec<_>>(),
                [
                    "mod notice PONG {",
                    "mod notice PONG   \"test\": true,",
                    "mod notice PONG   \"test2\": true",
                    "mod notice PONG }"
                ]
            );
        }
    }
}
#[test]
fn no_details() {
    ping("{}", false);
}
#[test]
fn details() {
    ping(r#"{"test":true,"test2":true}"#, false);
}
#[test]
fn valid_json() {
    ping("{}", true);
}
#[test]
fn invalid_json() {
    ping("{not: real\"json]", true);
}

// npm/cli@7acc37758c66bd6c7fb04d80e21b61c2e886a71a lib/commands/ping.js
// Extend the valid JSON fixture to cover positional arguments before options.
#[test]
fn ignores_operands_and_still_uses_the_configured_registry() {
    ping_with_args("{}", true, &["ignored"]);
}

#[test]
fn stale_cache_never_reports_reachability() {
    let tmp = tempfile::tempdir().unwrap();
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let reg = format!("http://{}/", socket.local_addr().unwrap());
    let url = format!("{reg}-/ping");
    let cache = tmp.path().join("_cacache");
    let sri = modpkg_ssri::from_data(b"{}", "sha512").unwrap().to_string();
    modpkg_cacache::write(&cache, &modpkg_ssri::Integrity::parse(&sri).unwrap(), b"{}").unwrap();
    modpkg_cacache::entry_index::insert(
        &cache,
        &format!("make-fetch-happen:request-cache:{url}"),
        Some(&sri),
        modpkg_cacache::entry_index::EntryOptions {
            metadata: Some(json!({"url":url})),
            size: Some(2),
            time: None,
        },
    )
    .unwrap();
    drop(socket);
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(tmp.path())
        .env("npm_config_cache", tmp.path())
        .env("npm_config_fetch_retries", "0")
        .args(["ping", "--registry", &reg])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("notice PING") && !err.contains("PONG"),
        "{err}"
    );
}
