//! npm/cli test/lib/commands/{dist-tag,profile,owner}.js with a loopback registry.
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::{Command, Output},
};
type Exchange = (&'static str, &'static str, &'static str);
fn invoke(args: &[&str], steps: Vec<Exchange>) -> Output {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}/", server.local_addr().unwrap());
    fs::write(
        d.join(".npmrc"),
        format!("registry={origin}\nfetch-timeout=1200\nfetch-retries=0"),
    )
    .unwrap();
    fs::write(d.join("package.json"), r#"{"name":"demo"}"#).unwrap();
    let worker = std::thread::spawn(move || {
        server.set_nonblocking(true).unwrap();
        for (request, body, response) in steps {
            let start = std::time::Instant::now();
            let socket = loop {
                if let Ok((s, _)) = server.accept() {
                    break s;
                }
                assert!(
                    start.elapsed().as_secs() < 4,
                    "request not received: {request}"
                );
                std::thread::sleep(std::time::Duration::from_millis(2));
            };
            socket.set_nonblocking(false).unwrap();
            let mut stream = BufReader::new(socket);
            let mut header = String::new();
            stream.read_line(&mut header).unwrap();
            assert_eq!(header.split(" HTTP/").next(), Some(request));
            let mut size = 0;
            loop {
                header.clear();
                assert!(stream.read_line(&mut header).unwrap() > 0);
                if header == "\r\n" {
                    break;
                }
                let header = header.to_ascii_lowercase();
                assert!(!header.starts_with("authorization:"));
                if let Some(length) = header.strip_prefix("content-length:") {
                    size = length.trim().parse().unwrap();
                }
            }
            let mut bytes = vec![0; size];
            stream.read_exact(&mut bytes).unwrap();
            assert_eq!(bytes, body.as_bytes());
            write!(stream.get_mut(),"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",response.len()).unwrap();
        }
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            cmd.env_remove(k);
        }
    }
    let output = cmd
        .current_dir(d)
        .env("HOME", d)
        .env("PREFIX", d)
        .env("npm_config_cache", d.join("cache"))
        .args(args)
        .arg("--registry")
        .arg(&origin)
        .output()
        .unwrap();
    worker.join().unwrap();
    output
}
fn success(args: &[&str], steps: Vec<Exchange>) -> String {
    let out = invoke(args, steps);
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

const LIST: Exchange = (
    "GET /-/package/demo/dist-tags",
    "",
    r#"{"latest":"1.0.0","next":"2.0.0","_etag":"tag"}"#,
);
#[test]
fn dist_tag_changes() {
    let add = ("PUT /-/package/demo/dist-tags/beta", r#""1.2.3""#, "{}");
    let remove = ("DELETE /-/package/demo/dist-tags/next", "", "{}");
    assert_eq!(
        success(&["dist-tag", "add", "demo@1.2.3", "beta"], vec![LIST, add]),
        "+beta: demo@1.2.3\n"
    );
    assert_eq!(
        success(&["dist-tag", "rm", "demo", "next"], vec![LIST, remove]),
        "-next: demo@2.0.0\n"
    );
    assert_eq!(success(&["dist-tag", "set", "demo@1.0.0"], vec![LIST]), "");
    let out = invoke(&["dist-tag", "remove", "demo", "missing"], vec![LIST]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not a dist-tag"));
    for tag in ["v1", "1.0.0", "~1.0", "..", "a/b", "a b"] {
        assert!(
            !invoke(&["dist-tag", "add", "demo@1.0.0", tag], vec![])
                .status
                .success()
        );
    }
}
#[test]
fn owner_list() {
    assert_eq!(
        success(
            &["owner", "ls"],
            vec![(
                "GET /demo",
                "",
                r#"{"maintainers":[{"name":"demo","email":"dev@example.invalid"}]}"#
            )]
        ),
        "demo <dev@example.invalid>\n"
    );
    assert_eq!(
        success(
            &["owner", "list", "other"],
            vec![("GET /other", "", r#"{"maintainers":[]}"#)]
        ),
        "no admin found\n"
    );
}
#[test]
fn profile_get() {
    let data = (
        "GET /-/npm/v1/user",
        "",
        r#"{"name":"demo","email":"demo@example.invalid","email_verified":true,"tfa":{"mode":"auth-only","pending":false,"recovery":"hidden"},"token":"hidden","cidr_whitelist":null}"#,
    );
    assert_eq!(
        success(
            &["profile", "get", "name,email", "two-factor auth"],
            vec![data]
        ),
        "demo\tdemo@example.invalid (verified)\tauth-only\n"
    );
    let output = success(&["profile", "get", "--json"], vec![data]);
    assert!(!output.contains("hidden"));
    let info: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(info["name"], "demo");
    assert!(info.get("cidr_whitelist").is_none());
    let output = success(&["profile", "get", "--parseable"], vec![data]);
    assert!(output.contains("tfa\tauth-only"));
    assert!(!output.contains("hidden"));
}

#[test]
fn access_packages_and_collaborators() {
    let packages = (
        "GET /-/org/example/package",
        "",
        r#"{"b":"read","a":"write"}"#,
    );
    assert_eq!(
        success(&["access", "list", "packages", "@example"], vec![packages]),
        "a: read-write\nb: read-only\n"
    );
    assert_eq!(
        success(
            &["access", "ls", "packages", "@example", "b"],
            vec![packages]
        ),
        "b: read-only\n"
    );
    let team = (
        "GET /-/team/example/test/package",
        "",
        r#"{"@example/pkg":"read"}"#,
    );
    assert_eq!(
        success(&["access", "list", "packages", "example:test"], vec![team]),
        "@example/pkg: read-only\n"
    );
    let collabs = (
        "GET /-/package/demo/collaborators",
        "",
        r#"{"alice":"read","bob":"write"}"#,
    );
    assert_eq!(
        success(
            &["access", "list", "collaborators", "demo", "alice"],
            vec![collabs]
        ),
        "alice: read-only\n"
    );
    let visibility = ("GET /-/package/demo/visibility", "", r#"{"public":false}"#);
    assert_eq!(
        success(&["access", "get", "status"], vec![visibility]),
        "demo: private\n"
    );
}
#[test]
fn org_roster() {
    let roster = (
        "GET /-/org/example/user",
        "",
        r#"{"bob":"admin","alice":"developer"}"#,
    );
    assert_eq!(
        success(&["org", "ls", "@example"], vec![roster]),
        "alice - developer\nbob - admin\n"
    );
    assert_eq!(
        success(
            &["org", "ls", "example", "bob", "--parseable"],
            vec![roster]
        ),
        "user\trole\nbob\tadmin\n"
    );
    assert_eq!(
        success(&["org", "ls", "example", "missing", "--json"], vec![roster]),
        "{}\n"
    );
    for input in ["..", "./a", "bad/token", "@org:team", "org?param"] {
        assert!(!invoke(&["org", "ls", input], vec![]).status.success());
    }
}
#[test]
fn teams_and_users() {
    let teams = (
        "GET /-/org/example/team?format=cli",
        "",
        r#"["example:z","example:a"]"#,
    );
    let users = (
        "GET /-/team/example/a/user?format=cli",
        "",
        r#"["zoe","alice"]"#,
    );
    assert_eq!(
        success(&["team", "ls", "example"], vec![teams]),
        "@example has 2 teams:\n@example:a\n@example:z\n"
    );
    assert_eq!(
        success(&["team", "ls", "@example:a"], vec![users]),
        "@example:a has 2 users:\nalice\nzoe\n"
    );
    assert_eq!(
        success(&["team", "ls", "example:a", "--parseable"], vec![users]),
        "alice\nzoe\n"
    );
    let rows: Value = serde_json::from_str(&success(
        &["team", "ls", "example:a", "--json"],
        vec![users],
    ))
    .unwrap();
    assert_eq!(rows, serde_json::json!(["alice", "zoe"]));
}
#[test]
fn token_list_redacted_and_paginated() {
    let first = (
        "GET /-/npm/v1/tokens",
        "",
        r#"{"objects":[{"key":"abcdef1234567890","token":"npm_hidden","cidr_whitelist":["192.0.2.0/24"],"name":"first","readonly":true,"created":"2025-01-02T00:00:00.000Z"}],"urls":{"next":"?page=2"}}"#,
    );
    let second = (
        "GET /-/npm/v1/tokens?page=2",
        "",
        r#"{"objects":[{"key":"abcdef2234567890","token":"npm_secret","name":"npm_secret","other":"unknown"}],"urls":{"next":null}}"#,
    );
    for args in [
        &["token", "ls"][..],
        &["token", "list", "--json"],
        &["token", "--parseable"],
    ] {
        let out = success(args, vec![first, second]);
        assert!(out.contains("abcdef1") && out.contains("abcdef2"));
        for sensitive in [
            "npm_",
            "hidden",
            "secret",
            "192.0.2.0",
            "234567890",
            "unknown",
        ] {
            assert!(!out.contains(sensitive));
        }
    }
    let bad = (
        "GET /-/npm/v1/tokens",
        "",
        r#"{"objects":[],"urls":{"next":"https://other.invalid/-/npm/v1/tokens"}}"#,
    );
    let out = invoke(&["token", "list"], vec![bad]);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("pagination"));
}

#[test]
fn deprecation_ranges_and_dry_run() {
    let get = (
        "GET /foo?write=true",
        "",
        r#"{"name":"foo","versions":{"1.0.0":{},"1.0.1":{},"1.0.1-pre":{}}}"#,
    );
    let one = (
        "PUT /foo",
        r#"{"name":"foo","versions":{"1.0.0":{"deprecated":"test"},"1.0.1":{},"1.0.1-pre":{}}}"#,
        "{}",
    );
    let all = (
        "PUT /foo",
        r#"{"name":"foo","versions":{"1.0.0":{"deprecated":"test"},"1.0.1":{"deprecated":"test"},"1.0.1-pre":{"deprecated":"test"}}}"#,
        "{}",
    );
    let clear = (
        "PUT /foo",
        r#"{"name":"foo","versions":{"1.0.0":{"deprecated":""},"1.0.1":{"deprecated":""},"1.0.1-pre":{"deprecated":""}}}"#,
        "{}",
    );
    assert_eq!(
        success(&["deprecate", "foo@1.0.0", "test"], vec![get, one]),
        ""
    );
    assert_eq!(success(&["deprecate", "foo", "test"], vec![get, all]), "");
    assert_eq!(success(&["undeprecate", "foo"], vec![get, clear]), "");
    assert_eq!(success(&["deprecate", "foo", ""], vec![get, clear]), "");
    let preview = invoke(&["deprecate", "foo", "test", "--dry-run"], vec![get]);
    assert!(preview.status.success());
    let logs = String::from_utf8(preview.stderr).unwrap();
    for v in ["1.0.0", "1.0.1", "1.0.1-pre"] {
        assert!(logs.contains(&format!("deprecating foo@{v} with message \"test\"")));
    }
    let none = invoke(&["deprecate", "foo@1.0.99", "ignored"], vec![get]);
    assert!(none.status.success());
    assert!(String::from_utf8_lossy(&none.stderr).contains("No version found"));
    for args in [
        &["deprecate"][..],
        &["deprecate", "foo"],
        &["deprecate", "foo@notaversion", "test"],
    ] {
        assert!(!invoke(args, vec![]).status.success());
    }
}

#[test]
fn dry_run_dist_tag_does_not_submit_changes() {
    assert_eq!(
        success(
            &["dist-tag", "add", "demo@1.2.3", "beta", "--dry-run"],
            vec![LIST]
        ),
        "+beta: demo@1.2.3\n"
    );
    assert_eq!(
        success(
            &["dist-tag", "remove", "demo", "next", "--dry-run"],
            vec![LIST]
        ),
        "-next: demo@2.0.0\n"
    );
    assert_eq!(
        success(&["dist-tag", "ls", "."], vec![LIST]),
        "latest: 1.0.0\nnext: 2.0.0\n"
    );
}
