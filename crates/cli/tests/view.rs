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
    command(d).args(args).output().unwrap()
}

fn command(d: &Path) -> Command {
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
        .env("MODPKG_LAUNCHER_NODE_VERSION", "v24.4.0")
        .env("npm_config_cache", d.join("cache"));
    command
}

// npm/cli 7acc3775 view.js and outdated.js set process.exitCode after
// rendering results. cli/exit-handler.js still finishes the command.
fn invoke_with_failure_status(d: &Path, args: &[&str]) -> Output {
    let mut args = args.to_vec();
    args.push("--logs-dir=records");
    let out = invoke(d, &args);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let path = fs::read_dir(d.join("records"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.to_string_lossy().ends_with("-debug-0.log"))
        .unwrap();
    let log = fs::read_to_string(path).unwrap();
    assert!(log.contains("verbose exit 1"), "{log}");
    out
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
        let request = String::from_utf8_lossy(&buffer[..read]).to_ascii_lowercase();
        for header in [
            "user-agent: fixture/v24.4.0-12.2.3-false",
            "npm-command: view",
            "pacote-version: 22.0.1",
            "pacote-req-type: packument",
            "pacote-pkg-id: registry:purple",
            "accept: application/json",
        ] {
            assert_eq!(
                request.lines().filter(|line| *line == header).count(),
                1,
                "{header}"
            );
        }
        let body=json!({"name":"purple","dist-tags":{"latest":"1.0.0"},"versions":{
          "1.0.0":{"name":"purple","version":"1.0.0","metadata":{"release":{"stable":true},"channels":["latest","next"],"empty":[]},"items":[{"tags":["one","two"]}]},
          "1.0.1":{"name":"purple","version":"1.0.1","metadata":{"channels":["next"]}},
          "invalid":{"version":"invalid"}}}).to_string();
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
    });
    let out = invoke(
        d,
        &[
            "info",
            ".",
            "--user-agent=fixture/{node-version}-{npm-version}-{workspaces}",
            "version",
        ],
    );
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
        (&["purple@1.0.1", "version"], json!(["1.0.1"])),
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
    // npm/cli 7acc3775 test/lib/commands/view.js "throws when version
    // not matched", extended to the original rawSpec of a registry alias.
    for spec in ["npm:purple@1.0.1", "npm:purple"] {
        let alias = format!("rename@{spec}");
        let args = ["view", "--offline", "--json", alias.as_str(), "version"];
        let out = invoke(d, &args);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        let error = &data["error"];
        assert_eq!(error["code"], "E404");
        let summary = format!("No match found for version {spec}");
        assert_eq!(error["summary"], summary);
    }
    let out = invoke(d, &["view", "--offline", "purple@2", "version"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("E404"));

    // npm/cli 7acc3775 view.js execWorkspaces prints the field heading
    // before lookup. Silent mode suppresses the diagnostic, not the status.
    let member = d.join("member");
    fs::create_dir(&member).unwrap();
    fs::rename(d.join("package.json"), member.join("package.json")).unwrap();
    let app = r#"{"name":"host","workspaces":["member"]}"#;
    fs::write(d.join("package.json"), app).unwrap();
    for level in ["--silent", "--loglevel=error"] {
        let mut args = vec!["view", "--offline", "--workspaces", level];
        args.extend([".@2", "version"]);
        let out = invoke(d, &args);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert_eq!(out.stdout, b"purple@2:\n");
        let err = String::from_utf8_lossy(&out.stderr);
        if level == "--silent" {
            assert!(err.is_empty(), "{err}");
        } else {
            assert!(err.contains("E404"), "{err}");
            assert!(err.contains("No match found for version 2"), "{err}");
            assert!(
                err.contains("The requested resource 'undefined@2'"),
                "{err}"
            );
        }
    }
    // npm/cli 7acc3775 view.js uses the workspace name as the error
    // key, but the packument's _id plus requested version in its detail.
    let args = ["view", "--workspaces", "--json", "--offline", ".@2"];
    let out = invoke_with_failure_status(d, &args);
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let error = &report["error"]["purple"];
    assert_eq!(error["code"], "E404");
    assert_eq!(error["summary"], "No match found for version 2");
    let detail = error["detail"].as_str().unwrap();
    assert!(detail.starts_with("The requested resource 'undefined@2'"));
    assert!(detail.ends_with("tarball, folder, http url, or git url."));
}

// npm/cli 7acc3775 lib/commands/view.js #getData parses the requested
// package before attempting a registry read.
#[test]
fn view_keeps_package_argument_error_codes_in_json() {
    let tmp = tempfile::tempdir().unwrap();
    for (spec, code) in [
        ("demo@bad tag", "EINVALIDTAGNAME"),
        ("bad?@1", "EINVALIDPACKAGENAME"),
        ("demo@unknown://pkg", "EUNSUPPORTEDPROTOCOL"),
    ] {
        let args = ["view", "--offline", "--json", "--silent", spec];
        let out = invoke(tmp.path(), &args);
        assert!(!out.status.success(), "{spec} {out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], code, "{report}");
    }
}

#[test]
fn outdated() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    fs::write(
        d.join(".npmrc"),
        format!("registry=http://{}/", listener.local_addr().unwrap()),
    )
    .unwrap();
    fs::write(d.join("package.json"),r#"{"name":"root","dependencies":{"example":"^1"},"devDependencies":{"absent":"*"},"optionalDependencies":{"optional":"*"}}"#).unwrap();
    let package = d.join("node_modules/example");
    fs::create_dir_all(&package).unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"name":"example","version":"1.0.0"}"#,
    )
    .unwrap();
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0; 4096];
        let mut read = 0;
        while !buffer[..read].ends_with(b"\r\n\r\n") {
            let n = stream.read(&mut buffer[read..]).unwrap();
            assert_ne!(n, 0);
            read += n;
        }
        assert!(buffer.starts_with(b"GET /example "));
        // npm/cli 7acc3775 outdated.js exposes homepage in --long mode.
        let homepage = "https://example.test/a\u{7f}b\u{85}tail";
        let body = json!({
            "name": "example", "homepage": homepage,
            "dist-tags": {"latest": "2.0.0"},
            "versions": {
                "1.0.0": {"name": "example", "version": "1.0.0"},
                "1.1.0": {"name": "example", "version": "1.1.0"},
                "2.0.0": {"name": "example", "version": "2.0.0"}
            },
            "time": {"1.0.0": "2019-01-01", "1.1.0": "2019-01-02", "2.0.0": "2020-01-01"}
        })
        .to_string();
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
    });
    let out = invoke(d, &["outdated", "--json", "--long"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    worker.join().unwrap();
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(data["example"]["current"], "1.0.0");
    assert_eq!(data["example"]["wanted"], "1.1.0");
    assert_eq!(data["example"]["latest"], "2.0.0");
    assert_eq!(data["example"]["type"], "dependencies");
    assert_eq!(
        data["example"]["homepage"],
        "https://example.test/a^?b^Etail"
    );
    assert_eq!(
        data["example"]["dependent"],
        d.file_name().unwrap().to_str().unwrap()
    );
    assert_eq!(data.as_object().unwrap().len(), 1);
    // npm/cli 7acc3775 test/lib/commands/outdated.js "outdated --long"
    // and "outdated --parseable --long" with controls in the homepage.
    for mode in ["--parseable", "--no-parseable"] {
        let out = invoke(d, &["outdated", "--offline", "--long", mode]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        let suffix = if mode == "--parseable" {
            ":dependencies:https://example.test/a^?b^Etail:\n"
        } else {
            "dependencies  https://example.test/a^?b^Etail\n"
        };
        assert!(text.ends_with(suffix), "{text:?}");
    }
    let out = invoke(
        d,
        &[
            "outdated",
            "--json",
            "--offline",
            "--before=2019-01-01",
            "example",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!({})
    );
    // npm/cli 7acc3775 test/lib/commands/outdated.js "outdated --omit=dev --omit=peer",
    // extended to cover flatOptions.legacyPeerDeps in outdated.js loadActual.
    fs::write(
        d.join("package.json"),
        r#"{"name":"root","peerDependencies":{"example":"^1"}}"#,
    )
    .unwrap();
    let check = |flags: &[&str], visible: bool| {
        let mut args = vec!["outdated", "--json", "--offline"];
        args.extend_from_slice(flags);
        let out = invoke(d, &args);
        assert!(out.stderr.is_empty(), "{args:?} {out:?}");
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        if visible {
            assert_eq!(out.status.code(), Some(1), "{args:?} {out:?}");
            assert_eq!(data["example"]["wanted"], "1.1.0");
        } else {
            assert!(out.status.success(), "{args:?} {out:?}");
            assert_eq!(data, json!({}));
        }
    };
    check(&["--legacy-peer-deps"], false);
    check(&["--legacy-peer-deps", "true"], false);
    check(&["--omit=peer"], false);
    check(&["--no-legacy-peer-deps"], true);
    let rc = d.join(".npmrc");
    let registry = fs::read_to_string(&rc).unwrap();
    fs::write(rc, format!("{registry}\nlegacy-peer-deps=true\n")).unwrap();
    check(&[], false);
    check(&["--no-legacy-peer-deps"], true);
    check(&["--legacy-peer-deps=false"], true);
    check(&["--legacy-peer-deps", "false"], true);

    // npm/cli 7acc3775 outdated.js loads the actual tree even in
    // lock-only mode and only uses positional names as dependency filters.
    fs::write(
        d.join("package.json"),
        r#"{"name":"root","dependencies":{"example":"^1"}}"#,
    )
    .unwrap();
    check(&["--package-lock-only"], true);
    check(&["--strict-peer-deps", "--no-bin-links"], true);
    check(&["--link"], true);
    check(&["--package", "other", "--no-progress"], true);
    // npm/cli 7acc3775 "outdated specific dep" with nopt's inline
    // non-boolean operands. Each name still filters the result set.
    check(&["--long=other"], false);
    check(&["--no-long=other"], false);
    check(&["--parseable=other"], false);
    check(&["--all=other"], false);
    check(&["--all=false"], true);
    let out = invoke(d, &["outdated", "--offline", "--json", "--long=example"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(data["example"]["type"], "dependencies");
    check(&["--", "other"], false);

    // npm/cli 7acc3775 test/lib/commands/outdated.js "workspaces".
    // Only installed workspace links contribute their direct dependencies
    // to the default report. Other targets remain queryable by name.
    let member = d.join("member");
    fs::create_dir(&member).unwrap();
    let pkg = r#"{"name":"member","version":"1.0.0","dependencies":{"example":"^1"}}"#;
    fs::write(member.join("package.json"), pkg).unwrap();
    let root = r#"{"name":"root","workspaces":["member"]}"#;
    fs::write(d.join("package.json"), root).unwrap();
    check(&[], false);
    check(&["--all"], true);
    check(&["example"], true);
    let link = d.join("node_modules/member");
    #[cfg(unix)]
    std::os::unix::fs::symlink("../member", &link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&member, &link).unwrap();
    check(&[], true);
    let root = r#"{"name":"root","dependencies":{"member":"file:member"}}"#;
    fs::write(d.join("package.json"), root).unwrap();
    check(&[], false);
    check(&["--all"], true);
    check(&["example"], true);
    assert!(!d.join("package-lock.json").exists());
}

// npm/cli 7acc3775 test/lib/commands/view.js "throws when unpublished" and
// lib/commands/view.js truthiness guard on time.unpublished.
#[test]
fn view_checks_the_unpublished_marker_before_selecting_versions() {
    for marker in [
        json!(false),
        Value::Null,
        json!({}),
        json!({"time":"2020-01-01"}),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        let worker = local_registry(
            d,
            "GET /prefix/orange ",
            json!({
                "_id":"orange", "name":"orange", "time":{"unpublished":marker},
                "dist-tags":{"latest":"1.0.0"},
                "versions":{"1.0.0":{"name":"orange","version":"1.0.0"}}
            }),
        );
        let out = invoke(d, &["view", "orange", "version", "--json"]);
        worker.join().unwrap();
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        if marker.is_object() {
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            assert_eq!(data["error"]["code"], "E404");
            let when = marker["time"].as_str().unwrap_or("undefined");
            assert_eq!(data["error"]["summary"], format!("Unpublished on {when}"));
        } else {
            assert!(out.status.success(), "{out:?}");
            assert_eq!(data, json!(["1.0.0"]));
        }
    }
}

// npm/cli 7acc3775 test/lib/commands/view.js "package with invalid version".
#[test]
fn view_reports_invalid_versions_at_info_level_only() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let worker = local_registry(
        d,
        "GET /prefix/orange ",
        json!({
            "name":"orange", "dist-tags":{"latest":"1.0.0"},
            "versions":{
                "bad-version":{"name":"orange","version":"bad-version"},
                "1.0.0":{"name":"orange","version":"1.0.0"}
            }
        }),
    );
    let mut args = vec!["view", "orange", "versions", "--json", "--loglevel=info"];
    for info in [true, false] {
        let out = invoke(d, &args);
        assert!(out.status.success(), "{out:?}");
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(data, json!(["1.0.0"]));
        let err = String::from_utf8_lossy(&out.stderr);
        let message = "info view Ignoring invalid version: bad-version";
        assert_eq!(err.contains(message), info, "{out:?}");
        args.extend(["--offline", "--loglevel=warn"]);
    }
    worker.join().unwrap();
}

fn local_registry(d: &Path, expected: &'static str, body: Value) -> std::thread::JoinHandle<()> {
    registry_response(d, expected, "200 OK", body)
}

fn registry_response(
    d: &Path,
    expected: &'static str,
    status: &'static str,
    body: Value,
) -> std::thread::JoinHandle<()> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    fs::write(
        d.join(".npmrc"),
        format!("registry=http://{}/prefix/", listener.local_addr().unwrap()),
    )
    .unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0; 4096];
        let mut read = 0;
        while !buffer[..read].ends_with(b"\r\n\r\n") {
            let n = stream.read(&mut buffer[read..]).unwrap();
            assert_ne!(n, 0);
            read += n;
        }
        assert!(
            buffer.starts_with(expected.as_bytes()),
            "{}",
            String::from_utf8_lossy(&buffer[..read])
        );
        let body = body.to_string();
        write!(stream,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
    })
}

// npm/cli 7acc3775 lib/utils/error-message.js E403, with the registry
// transport's generic summary in place of the URL and remote body.
#[test]
fn forbidden_registry_labels_terminal_advice_without_echoing_remote_text() {
    let source = include_str!("fixtures/error-report.json");
    let fixture: Value = serde_json::from_str(source).unwrap();
    let advice = fixture["E403"]["detail"][0][1].as_str().unwrap();
    for silent in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        let server = registry_response(
            d,
            "GET /prefix/sample ",
            "403 Forbidden",
            json!({"error":"private registry message"}),
        );
        let mut args = vec!["view", "sample", "--json", "--no-update-notifier"];
        if silent {
            args.push("--silent");
        }
        let out = invoke(d, &args);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let summary = "registry request failed";
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap(),
            json!({"error":{"code":"E403","summary":summary,"detail":advice}})
        );
        server.join().unwrap();
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let reference = tempfile::tempdir().unwrap();
            let dir = reference.path();
            let registry = registry_response(
                dir,
                "GET /prefix/sample ",
                "403 Forbidden",
                json!({"error":"private registry message"}),
            );
            let npm = Command::new("node")
                .arg(oracle)
                .args(&args)
                .current_dir(dir)
                .env("CI", "true")
                .env("HOME", dir)
                .env("USERPROFILE", dir)
                .env("npm_config_cache", dir.join("cache"))
                .env("npm_config_fetch_retries", "0")
                .output()
                .unwrap();
            assert_eq!(npm.status.code(), out.status.code(), "{npm:?}");
            let doc: Value = serde_json::from_slice(&npm.stdout).unwrap();
            assert_eq!(doc["error"]["code"], "E403");
            assert_eq!(doc["error"]["detail"], advice);
            let terminal = String::from_utf8(npm.stderr).unwrap();
            if silent {
                assert!(terminal.is_empty(), "{terminal}");
            } else {
                assert!(terminal.contains("npm error code E403"));
                assert!(terminal.contains(&format!("npm error 403 {advice}")));
            }
            registry.join().unwrap();
        }
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(!err.contains("private registry message"));
        assert!(!err.contains("/prefix/sample"));
        if silent {
            assert!(err.is_empty(), "{err}");
        } else {
            let rows: Vec<_> = err
                .lines()
                .filter(|s| s.starts_with("mod error "))
                .filter(|s| !s.starts_with("mod error A complete log"))
                .collect();
            assert_eq!(
                rows,
                [
                    "mod error code E403".to_string(),
                    format!("mod error 403 {summary}"),
                    format!("mod error 403 {advice}"),
                ]
            );
        }
    }
}

#[test]
fn ping() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let server = local_registry(d, "GET /prefix/-/ping ", json!({"ok":true}));
    let out = invoke(d, &["ping", "--json"]);
    assert!(out.status.success(), "{out:?}");
    server.join().unwrap();
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["details"], json!({"ok":true}));
    assert!(doc["time"].is_number());
    assert!(doc["registry"].as_str().unwrap().ends_with("/prefix/"));
    let out = invoke(d, &["ping", "--registry=https://user:secret@reg.example"]);
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("secret"));
}
#[test]
fn local_whoami() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    fs::write(d.join(".npmrc"), "registry=https://reg.example/\n").unwrap();
    let out = invoke(d, &["whoami"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ENEEDAUTH"));
    fs::write(d.join(".npmrc"),"registry=https://reg.example/\n//reg.example/:username=alice\n//reg.example/:_password=cHc=\n").unwrap();
    let out = invoke(d, &["whoami", "--json", "--offline"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"\"alice\"\n");
}
#[test]
fn list_dist_tags() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let server = local_registry(
        d,
        "GET /prefix/-/package/@local%2fexample/dist-tags ",
        json!({"latest":"2.0.0","_etag":"private","beta":"2.1.0-beta"}),
    );
    let out = invoke(d, &["dist-tag", "ls", "@local/example"]);
    assert!(out.status.success(), "{out:?}");
    server.join().unwrap();
    assert_eq!(out.stdout, b"beta: 2.1.0-beta\nlatest: 2.0.0\n");
}
#[test]
fn search() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let server = local_registry(
        d,
        "GET /prefix/-/v1/search?text=foo+bar&size=2&from=0&quality=0.65&popularity=0.98&maintenance=0.5 ",
        json!({"objects":[{"package":{"name":"a","maintainers":[{"username":"blocked"}]}},{"package":{"name":"b","version":"1.2.3"}}]}),
    );
    let out = invoke(
        d,
        &[
            "search",
            "FOO",
            "bar",
            "--json",
            "--searchlimit=2",
            "--searchexclude=blocked",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    server.join().unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!([{"name":"b","version":"1.2.3"}])
    );
}

#[test]
fn workspace_dist_tags_and_view_honor_scoped_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    fs::create_dir_all(d.join("packages/demo")).unwrap();
    fs::write(
        d.join("package.json"),
        r#"{"name":"app","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::write(
        d.join("packages/demo/package.json"),
        r#"{"name":"@team/demo","version":"1.0.0"}"#,
    )
    .unwrap();
    let configure = || {
        let raw = fs::read_to_string(d.join(".npmrc")).unwrap();
        let registry = raw
            .trim()
            .strip_prefix("registry=")
            .unwrap()
            .replace("/prefix/", "/private/team");
        fs::write(d.join(".npmrc"),format!("registry=http://127.0.0.1:1/\n@team:registry={registry}\n//elsewhere.example/:_authToken=fake\nfetch-retries=0\nfetch-timeout=2000")).unwrap();
    };
    let tags = json!({"latest":"1.0.0","beta":"2.0.0-beta","_etag":"private"});
    let server = local_registry(
        d,
        "GET /private/team/-/package/@team%2fdemo/dist-tags ",
        tags.clone(),
    );
    configure();
    let out = invoke(d, &["dist-tag", "ls", "-w", "@team/demo"]);
    assert!(out.status.success(), "{out:?}");
    server.join().unwrap();
    assert_eq!(
        out.stdout,
        b"@team/demo:\nbeta: 2.0.0-beta\nlatest: 1.0.0\n"
    );
    let pack = json!({"name":"@team/demo","keywords":["team","demo"],"dist-tags":{"beta":"2.0.0-beta","latest":"1.0.0"},"maintainers":[{"name":"Bob","email":"bob@example.invalid"}],"versions":{"1.0.0":{"version":"1.0.0","name":"@team/demo","dependencies":{"other":"^3"},"keywords":["version-only"],"bin":{"demo":"./run.js"},"dist":{"unpackedSize":4200}}}});
    let server = local_registry(d, "GET /private/team/@team%2fdemo ", pack);
    configure();
    let out = invoke(d, &["view", ".", "version", "--workspaces", "--json"]);
    assert!(out.status.success(), "{out:?}");
    server.join().unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!({"@team/demo":["1.0.0"]})
    );
    let out = invoke(d, &["view", "@team/demo", "--offline"]);
    assert!(out.status.success(), "{out:?}");
    let display = String::from_utf8(out.stdout).unwrap();
    for expected in [
        "keywords: team, demo",
        "bin: demo",
        ".unpackedSize: 4.2 kB",
        "dependencies:\nother: ^3",
        "maintainers:\n- Bob <bob@example.invalid>",
        "dist-tags:\nlatest: 1.0.0\nbeta: 2.0.0-beta",
    ] {
        assert!(display.contains(expected), "{expected}: {display}");
    }
}

#[test]
fn regex_search_exclusions_and_parseable_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let server = local_registry(
        d,
        "GET /prefix/-/v1/search?text=query&size=20&from=0&quality=0.65&popularity=0.98&maintenance=0.5 ",
        json!({"objects":[
            {"package":{"name":"blocked-2","version":"1.0.0"}},
            {"package":{"name":"foo","keywords":["skip"]}},
            {"package":{"name":"unversioned","maintainers":[]}},
            {"package":{"name":"demo","version":"1.0.0","description":"a\tb","date":"2022-01-01T01:23:00.000Z","keywords":"one, two"}}
        ]}),
    );
    let out = invoke(
        d,
        &[
            "search",
            "-p",
            "Query",
            "--searchexclude",
            "/^BLOCKED-[0-9]/ SKIP",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    server.join().unwrap();
    // npm/cli 7acc3775 search.js "<name> --parseable" filters falsy
    // versions but preserves the empty keywords array as a final column.
    let expected = b"unversioned\tprehistoric\t\ndemo\ta b\t2022-01-01\t1.0.0\tone,two\n";
    assert_eq!(out.stdout, expected);
    let out = invoke(d, &["search", "query", "--searchexclude=/[/", "--offline"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("invalid searchexclude"));
}

#[test]
fn searchopts_apply_sort_weights_without_replacing_registry() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let pkg = json!({"name":"pkg","date":"2024-01-01T01:00:00Z"});
    let server = local_registry(
        d,
        "GET /prefix/-/v1/search?text=pkg&size=20&from=4&quality=1&popularity=0&maintenance=0 ",
        json!({"objects":[{"package":pkg,"score":{"final":1}}]}),
    );
    let out = invoke(
        d,
        &[
            "search",
            "pkg",
            "--json",
            "--searchopts=from=4&sortBy=quality&registry=http%3A%2F%2F127.0.0.1%3A1",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    server.join().unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!([{"name":"pkg","date":"2024-01-01T01:00:00.000Z"}])
    );
}

#[test]
fn offline_search_is_bound_to_registry_query_and_cache_policy() {
    for (header, cached) in [
        ("", true),
        ("Cache-Control: no-store\r\n", false),
        ("Cache-Control: private\r\n", false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        fs::write(
            d.join(".npmrc"),
            format!("registry=http://{address}/custom/\nfetch-retries=0"),
        )
        .unwrap();
        let thread = std::thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            let (socket, _) = server.accept().unwrap();
            let mut conn = BufReader::new(socket);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(conn.read_line(&mut headers).unwrap() > 0);
            }
            assert!(headers.starts_with("GET /custom/-/v1/search?text=demo&"));
            let body = r#"{"objects":[{"package":{"name":"demo","version":"1.0.0"}}]}"#;
            write!(
                conn.get_mut(),
                "HTTP/1.1 200 OK\r\n{header}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let initial = invoke(d, &["search", "demo", "--json"]);
        assert!(initial.status.success(), "{initial:?}");
        thread.join().unwrap();
        // npm/cli 7acc3775 lib/commands/search.js logs completion only
        // after the search pipeline resolves, including offline replays.
        let args = [
            "search",
            "demo",
            "--offline",
            "--json",
            "--loglevel=silly",
            "--color=false",
        ];
        let replay = invoke(d, &args);
        let err = String::from_utf8_lossy(&replay.stderr);
        let start = "mod silly search searching packages";
        let finish = "mod silly search search completed";
        assert!(err.contains(start), "{err}");
        assert_eq!(err.contains(finish), cached, "{err}");
        assert_eq!(replay.status.success(), cached, "{replay:?}");
        if cached {
            assert_eq!(initial.stdout, replay.stdout);
        }
        let other = invoke(
            d,
            &[
                "search",
                "demo",
                "--offline",
                "--searchopts=from=1",
                "--json",
            ],
        );
        assert!(!other.status.success());
        assert!(String::from_utf8_lossy(&other.stderr).contains("ENOTCACHED"));
        fs::write(
            d.join(".npmrc"),
            format!("registry=http://{address}/other/"),
        )
        .unwrap();
        assert!(!invoke(d, &["search", "demo", "--offline"]).status.success());
    }
}

#[test]
fn local_directory_and_git_subdir_packuments() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = root.join("src");
    let child = source.join("packages/child");
    fs::create_dir_all(&child).unwrap();
    fs::write(
        source.join("package.json"),
        r#"{"name":"root","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"fixture-child","version":"2.0.0","description":"from the subdirectory"}"#,
    )
    .unwrap();
    for args in [
        &["init", "--quiet", "--template="][..],
        &["add", "."],
        &["commit", "-qm", "fixture"],
    ] {
        let out = Command::new("git")
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .current_dir(&source)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", root.join("empty"))
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    let git = format!(
        "git+{}#HEAD::path:packages/child",
        url::Url::from_file_path(&source).unwrap()
    );
    for (raw, allow, deny) in [
        (git.as_str(), "--allow-git=root", "--allow-git=none"),
        (
            "./src/packages/child",
            "--allow-directory=all",
            "--allow-directory=none",
        ),
    ] {
        let out = invoke(root, &["view", raw, "description", "--offline", allow]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().trim(),
            "from the subdirectory"
        );
        let denied = invoke(root, &["view", raw, "description", "--offline", deny]);
        assert!(!denied.status.success(), "{denied:?}");
        assert!(
            String::from_utf8_lossy(&denied.stderr).contains("EALLOW"),
            "{denied:?}"
        );
    }
}

#[test]
fn local_file_view_applies_npm_version_projection() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("package.tgz"),
        include_bytes!("../../pacote/tests/fixtures/abbrev-1.1.1.tgz"),
    )
    .unwrap();
    // npm 12 view treats raw file specs as the version selector. The
    // archive is readable, but no version matches "./package.tgz".
    for (mode, code) in [("root", "E404"), ("all", "E404"), ("none", "EALLOWFILE")] {
        let out = invoke(
            tmp.path(),
            &[
                "view",
                "./package.tgz",
                "name",
                "--offline",
                &format!("--allow-file={mode}"),
            ],
        );
        assert!(!out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(code),
            "{out:?}"
        );
    }
}

#[test]
fn direct_archive_metadata_requires_explicit_permission() {
    let d = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let url = format!("http://{address}/abbrev.tgz");
    fs::write(d.path().join(".npmrc"),format!("registry=http://{address}/\n//{address}/:_authToken=fixture-secret\nfetch-retries=0\nfetch-timeout=1500\n")).unwrap();
    let denied = invoke(d.path(), &["view", &url, "version"]);
    assert!(!denied.status.success());
    assert!(
        String::from_utf8_lossy(&denied.stderr).contains("EALLOWREMOTE"),
        "{denied:?}"
    );
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut bytes = [0; 4096];
        let mut pos = 0;
        while !bytes[..pos].ends_with(b"\r\n\r\n") {
            let n = stream.read(&mut bytes[pos..]).unwrap();
            assert_ne!(n, 0);
            pos += n;
        }
        let request = String::from_utf8_lossy(&bytes[..pos]).to_ascii_lowercase();
        assert!(request.starts_with("get /abbrev.tgz "));
        assert!(request.contains("pacote-req-type: tarball"));
        assert!(request.contains(&format!(
            "pacote-pkg-id: remote:http://{address}/abbrev.tgz"
        )));
        assert!(!request.contains("authorization") && !request.contains("fixture-secret"));
        let data = include_bytes!("../../pacote/tests/fixtures/abbrev-1.1.1.tgz");
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            data.len()
        )
        .unwrap();
        stream.write_all(data).unwrap();
    });
    let out = invoke(
        d.path(),
        &["view", &url, "version", "--allow-remote=root", "--json"],
    );
    // npm 12.2.3 fetches the archive, then uses the URL as a version
    // selector, exactly as it does for a local tarball.
    assert!(!out.status.success(), "{out:?}");
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("E404") && error.contains(&url), "{out:?}");
    server.join().unwrap();
}

// npm/cli 7acc3775 test/lib/commands/view.js "package with no repo or
// homepage", extended with #prettyView's empty optional display fields.
#[test]
fn pretty_view_uses_packument_keywords_and_skips_empty_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let worker = local_registry(
        d,
        "GET /prefix/navy ",
        json!({
            "name":"navy","dist-tags":{"latest":"1.0.0"},
            "maintainers":[{"name":"Bob","email":""}],
            "versions":{"1.0.0":{
                "name":"navy","version":"1.0.0","license":"","homepage":"",
                "description":"","keywords":["version-only"],
                "dist":{"integrity":"","unpackedSize":0}
            }}
        }),
    );
    let out = invoke(d, &["view", "navy", "--no-color"]);
    worker.join().unwrap();
    assert!(out.status.success(), "{out:?}");
    let expected = concat!(
        "\nnavy@1.0.0 | Proprietary | deps: none | versions: 1\n",
        "\ndist\n.tarball: undefined\n.shasum: undefined\n",
        "\nmaintainers:\n- Bob\n",
        "\ndist-tags:\nlatest: 1.0.0\n",
    );
    assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
}

// npm/cli 7acc3775 test/lib/commands/view.js "package with homepage",
// extended to missing person fields and partially dated dist-tags.
#[test]
fn pretty_view_coerces_person_fields_and_orders_undated_tags() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let worker = local_registry(
        d,
        "GET /prefix/mint ",
        json!({
            "name":"mint",
            "dist-tags":{"latest":"1.1.0","vintage":"1.0.0","wip":"1.1.0"},
            "time":{"1.0.0":"1999-03-03T00:00:00.000Z"},
            "maintainers":[{"name":"Ana"},{"email":"b@example.test"},{"name":"Stu","email":null}],
            "versions":{
                "1.0.0":{"name":"mint","version":"1.0.0","dist":{}},
                "1.1.0":{"name":"mint","version":"1.1.0","dist":{},"_npmUser":{"name":"Alice"}}
            }
        }),
    );
    let out = invoke(d, &["view", "mint", "--no-color"]);
    worker.join().unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    let expected = concat!(
        "\nmaintainers:\n- Ana <undefined>\n- undefined <b@example.test>\n- Stu <null>\n",
        "\ndist-tags:\nlatest: 1.1.0\nwip: 1.1.0\nvintage: 1.0.0\n",
        "\npublished by Alice <undefined>\n",
    );
    assert!(text.ends_with(expected), "{text}");
}

// npm/cli 7acc3775 test/lib/commands/view.js "all workspaces array field
// --json" and search.js "<name> --json" use JSON.stringify for numbers.
#[test]
fn registry_output_uses_js_numbers_in_pretty_and_compact_json() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let numbers = json!([-0.0, 1.0, 1e-6, 1e21, 9007199254740993_i64, "1e-6"]);
    let worker = local_registry(
        d,
        "GET /prefix/mint ",
        json!({
            "name":"mint","dist-tags":{"latest":"1.0.0"},
            "versions":{"1.0.0":{"name":"mint","version":"1.0.0","values":numbers}}
        }),
    );
    let out = invoke(d, &["view", "mint", "values", "--json"]);
    worker.join().unwrap();
    assert!(out.status.success(), "{out:?}");
    let expected = "[\n  0,\n  1,\n  0.000001,\n  1e+21,\n  9007199254740992,\n  \"1e-6\"\n]\n";
    assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);

    let worker = local_registry(
        d,
        "GET /prefix/-/v1/search?text=mint&size=2&from=0&quality=0.65&popularity=0.98&maintenance=0.5 ",
        json!({"objects":[{"package":{"name":"mint","maintainers":[],"values":numbers}}]}),
    );
    let out = invoke(d, &["search", "mint", "--searchlimit=2", "--json"]);
    worker.join().unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    let compact = r#""values":[0,1,0.000001,1e+21,9007199254740992,"1e-6"]"#;
    assert!(text.contains(compact), "{text:?}");
}

// npm/cli 7acc3775 lib/npm.js execCommandClass and test/lib/commands/search.js
// "no args": workspace support is checked first, then local devEngines,
// then command-specific argument validation or registry access.
#[test]
fn registry_reads_check_developer_engines_before_lookup() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let owner = r#"{"name":"app","devEngines":{"cpu":{"name":"impossible"}}}"#;
    fs::write(d.join("package.json"), owner).unwrap();
    for args in [
        &["view", "mint", "version"][..],
        &["search", "mint"],
        &["search"],
    ] {
        let mut command = args.to_vec();
        command.extend(["--offline", "--json", "--silent"]);
        let out = invoke(d, &command);
        assert!(!out.status.success(), "{args:?} {out:?}");
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(data["error"]["code"], "EBADDEVENGINES", "{args:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
    }
    let out = invoke(d, &["search", "--workspaces", "--offline"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("ENOWORKSPACES"), "{err}");
    assert!(!err.contains("EBADDEVENGINES"), "{err}");
    for flag in ["--force", "-f", "--global"] {
        let out = invoke(d, &["search", flag, "--offline"]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains("search must be called with arguments"),
            "{err}"
        );
        assert_eq!(err.contains("warn EBADDEVENGINES"), flag != "--global");
    }
}

// npm/cli 7acc3775 lib/npm.js execCommandClass applies the owner check
// before resolving a path, printing the PING notice or inspecting packages.
#[test]
fn developer_engines_precede_local_paths_and_registry_requests() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let owner = r#"{"name":"app","devEngines":{"cpu":{"name":"impossible"}}}"#;
    fs::write(d.join("package.json"), owner).unwrap();
    for args in [
        &["prefix"][..],
        &["root"],
        &["ping"],
        &["dist-tag", "ls", "mint"],
        &["fund"],
        &["rebuild"],
    ] {
        let mut command = args.to_vec();
        if matches!(args[0], "ping" | "dist-tag") {
            command.push("--offline");
        }
        let out = invoke(d, &command);
        assert_eq!(out.status.code(), Some(1), "{args:?} {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("mod error code EBADDEVENGINES"), "{err}");
        assert!(!err.contains("notice PING"), "{err}");
        assert!(out.stdout.is_empty(), "{args:?} {out:?}");
    }
}

// npm/cli 7acc3775 test/lib/commands/view.js "package with
// _npmUser.trustedPublisher shows cleaned up property with --json" and
// lib/commands/view.js cleanup/unparsePerson on array-valued fields.
#[test]
fn view_interpolates_truthy_person_fields_and_keeps_other_objects() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let people = json!([
        {"name":7,"email":true,"url":["a","b"]},
        {"name":["One",null,"Two"],"email":{"tag":"x"}},
        {"name":"C","email":false},
        {"name":"D","email":[],"trustedPublisher":true},
        {"name":false},
        {"name":"E","extra":"value"}
    ]);
    let pack = json!({
        "name":"mint","dist-tags":{"latest":"1.0.0"},
        "versions":{"1.0.0":{"name":"mint","version":"1.0.0","maintainers":people}}
    });
    let worker = local_registry(root, "GET /prefix/mint ", pack);
    let out = invoke(root, &["view", "mint", "maintainers", "--json"]);
    worker.join().unwrap();
    assert!(out.status.success(), "{out:?}");
    let actual: Value = serde_json::from_slice(&out.stdout).unwrap();
    let expected = json!([
        "7 <true> (a,b)",
        "One,,Two <[object Object]>",
        {"name":"C","email":false},
        "D <>",
        {"name":false},
        {"name":"E","extra":"value"}
    ]);
    assert_eq!(actual, expected);
}

// npm/cli 7acc3775 test/lib/commands/view.js "package with --json and
// single string arg", through display.js and format.js STRIP_C01.
#[test]
fn view_escapes_control_characters_after_projecting_a_string_field() {
    let description = " \tbefore\x03x\x1b[2J\x7f\u{91}\r\nafter\u{85} ";
    for json in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pack = json!({
            "name":"mint","dist-tags":{"latest":"1.0.0"},
            "versions":{"1.0.0":{"name":"mint","version":"1.0.0","description":description}}
        });
        let worker = local_registry(root, "GET /prefix/mint ", pack);
        let flag = if json { "--json" } else { "--no-color" };
        let out = invoke(root, &["view", "mint", "description", flag]);
        worker.join().unwrap();
        assert!(out.status.success(), "{out:?}");
        if json {
            let actual: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(actual, json!([" \tbefore\x03x\x1b[2J^?^Q\r\nafter^E "]));
        } else {
            assert_eq!(out.stdout, b"before^Cx^[[2J^?^Q\nafter^E\n");
        }
    }
}

// npm/cli 7acc3775 lib/commands/outdated.js buffers one object. When it
// owns index zero, lib/utils/display.js merges into an array.
#[test]
fn outdated_json_preserves_the_index_zero_buffer_shape() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    fs::write(
        d.join("package.json"),
        r#"{"name":"app","dependencies":{"0":"*"}}"#,
    )
    .unwrap();
    let package = d.join("node_modules/0");
    fs::create_dir_all(&package).unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"name":"0","version":"1.0.0"}"#,
    )
    .unwrap();
    let body = json!({
        "name": "0",
        "dist-tags": {"latest":"2.0.0"},
        "versions": {
            "1.0.0": {"name":"0","version":"1.0.0"},
            "2.0.0": {"name":"0","version":"2.0.0"}
        }
    });
    let worker = local_registry(d, "GET /prefix/0 ", body);
    let out = invoke_with_failure_status(d, &["outdated", "--json"]);
    assert!(out.stderr.is_empty(), "{out:?}");
    worker.join().unwrap();
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(data.as_array().unwrap().len(), 1);
    assert_eq!(data[0]["current"], "1.0.0");
    assert_eq!(data[0]["wanted"], "2.0.0");
}

// npm/cli 7acc3775 test/lib/commands/outdated.js "outdated --long",
// "--json --long" and "--parseable --long" with raw manifest metadata.
#[test]
fn outdated_preserves_typed_versions_and_formats_text_by_mode() {
    let run = |version: Value, mode: &str| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = r#"{"name":"app","dependencies":{"dep":"*"}}"#;
        fs::write(root.join("package.json"), pkg).unwrap();
        let dep = root.join("node_modules/dep");
        fs::create_dir_all(&dep).unwrap();
        let installed = json!({"name":"dep","version":version});
        fs::write(dep.join("package.json"), installed.to_string()).unwrap();
        let body = json!({
            "name":"dep", "homepage":["a","b"],
            "dist-tags":{"latest":"2.0.0"},
            "versions":{"2.0.0":{"name":"dep","version":"2.0.0"}}
        });
        let worker = local_registry(root, "GET /prefix/dep ", body);
        let out = invoke(root, &["outdated", "--long", mode]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        worker.join().unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let json: Value = serde_json::from_str(&run(json!(42), "--json")).unwrap();
    assert_eq!(json["dep"]["current"], 42);
    assert_eq!(json["dep"]["homepage"], json!(["a", "b"]));
    let line = run(json!(42), "--parseable");
    assert!(line.contains(":dep@2.0.0:dep@42:dep@2.0.0:"), "{line}");
    assert!(line.ends_with(":dependencies:a,b:\n"), "{line}");
    let missing = run(json!(false), "--parseable");
    assert!(missing.contains(":MISSING:"), "{missing}");
    let table = run(json!(false), "--no-color");
    let row = table.lines().nth(1).unwrap();
    assert_eq!(row.split_whitespace().nth(1), Some("false"));
    assert!(row.ends_with("a,b"), "{table}");

    // npm/cli 7acc3775 outdated.js #pretty, "should display outdated deps".
    // text-table pads by the visible UTF-16 length of current.
    let styled = run(json!("\x1b[33m1.0.0\x1b[39m"), "--no-color");
    let row = styled.lines().nth(1).unwrap();
    let prefix = "dep        \x1b[33m1.0.0\x1b[39m   2.0.0   2.0.0  ";
    assert!(row.starts_with(prefix), "{styled:?}");
    // An array can print like the wanted version without being strictly equal.
    let color = run(json!(["2.0.0"]), "--color=always");
    assert!(color.contains("\x1b[31mdep\x1b[39m"), "{color:?}");
}

// npm/cli 7acc3775 test/lib/commands/outdated.js min-release-age-exclude:
// before hides the newer version, exact and glob exclusions restore it.
#[test]
fn outdated_before_and_release_age_exclusions_apply_to_both_picks() {
    for pattern in [None, Some("timed"), Some("tim*")] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = r#"{"name":"project","version":"1.0.0","dependencies":{"timed":"^1.0.0"}}"#;
        fs::write(root.join("package.json"), pkg).unwrap();
        let dep = root.join("node_modules/timed");
        fs::create_dir_all(&dep).unwrap();
        let child = r#"{"name":"timed","version":"1.0.0"}"#;
        fs::write(dep.join("package.json"), child).unwrap();
        let body = json!({
            "name":"timed", "dist-tags":{"latest":"2.0.0"},
            "versions":{"1.0.0":{"version":"1.0.0"},"2.0.0":{"version":"2.0.0"}},
            "time":{
                "1.0.0":"2020-01-01T00:00:00.000Z",
                "2.0.0":"2020-06-01T00:00:00.000Z"
            }
        });
        let worker = local_registry(root, "GET /prefix/timed ", body);
        let mut args = vec!["outdated", "--json", "--before=2020-03-01"];
        if let Some(pattern) = pattern {
            args.extend(["--min-release-age-exclude", pattern]);
        }
        let out = invoke(root, &args);
        let code = i32::from(pattern.is_some());
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        worker.join().unwrap();
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        if pattern.is_some() {
            assert_eq!(data["timed"]["current"], "1.0.0");
            assert_eq!(data["timed"]["wanted"], "1.0.0");
            assert_eq!(data["timed"]["latest"], "2.0.0");
        } else {
            assert_eq!(data, json!({}));
        }
    }
}

// npm/cli 7acc3775 node_modules/nopt/lib/nopt-lib.js clean and
// node_modules/npm-registry-fetch/lib/index.js fetch options.
#[test]
fn view_accepts_integer_transport_options_in_javascript_numeric_notation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let body = json!({
        "name":"timed", "dist-tags":{"latest":"2.0.0"},
        "versions":{"2.0.0":{"name":"timed","version":"2.0.0"}}
    });
    let worker = local_registry(root, "GET /prefix/timed ", body);
    let out = invoke(
        root,
        &[
            "view",
            "timed",
            "version",
            "--fetch-timeout=5e3",
            "--maxsockets=0x4",
            "--fetch-retries=0x1",
            "--fetch-retry-factor=2.0",
            "--fetch-retry-mintimeout=0b0",
            "--fetch-retry-maxtimeout=0o10",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    assert_eq!(out.stdout, b"2.0.0\n");
    worker.join().unwrap();
}

// npm/cli 7acc3775 test/lib/commands/view.js "throw error if package.json has no name"
// and View.exec's template interpolation for truthy names before appending the version.
#[test]
fn local_view_checks_name_truthiness_before_interpolating_the_version() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    for name in [json!(false), json!(0), json!(""), Value::Null] {
        fs::write(d.join("package.json"), json!({"name":name}).to_string()).unwrap();
        let out = invoke(d, &["view", ".@1", "version", "--offline"]);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("Invalid package.json, no \"name\""));
    }

    fs::write(d.join("package.json"), r#"{"name":["mint"]}"#).unwrap();
    let server = local_registry(
        d,
        "GET /prefix/mint ",
        json!({
            "_id":"mint", "name":"mint", "dist-tags":{"latest":"2.0.0"},
            "versions":{"1.0.0":{"version":"1.0.0"},"2.0.0":{"version":"2.0.0"}}
        }),
    );
    let out = invoke(d, &["view", ".@1", "version"]);
    assert!(out.status.success(), "{out:?}");
    server.join().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "1.0.0");
}

// npm/cli 7acc3775 test/lib/commands/view.js green fixture and #prettyView:
// Object.keys(manifest.bin), but packu.versions.length even with a release override.
#[test]
fn pretty_view_lists_bin_keys_and_counts_packument_versions() {
    for (bin, keys) in [
        (json!("🍒x"), "0, 1, 2"),
        (json!(["a", "b"]), "0, 1"),
        (json!({"20":"a","5":"b","mint":"c"}), "5, 20, mint"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        let worker = local_registry(
            d,
            "GET /prefix/mint ",
            json!({
                "name":"mint","dist-tags":{"latest":"1.0.0"},
                "versions":{"1.0.0":{
                    "name":"mint","version":"1.0.0","versions":[],"bin":bin,"dist":{}
                }}
            }),
        );
        let out = invoke(d, &["view", "mint", "--no-color"]);
        assert!(out.status.success(), "{out:?}");
        worker.join().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains(&format!("versions: 1\n\nbin: {keys}\n")), "{text}");
    }
}

// npm/cli 7acc3775 test/lib/commands/view.js "package with homepage".
// #prettyView uses template interpolation and Chalk, even for non-string fields.
#[test]
fn pretty_view_includes_coerced_values_in_every_metadata_section() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let body = json!({
        "name":"mint", "dist-tags":{"latest":"1.0.0","preview":2},
        "keywords":["a",true,null], "maintainers":[{"name":1,"email":["x","y"]}],
        "versions":{"1.0.0":{
            "name":"mint","version":"1.0.0","description":["x","y"],
            "homepage":{"url":["h","p"]},"deprecated":1,
            "dist":{"tarball":null,"shasum":123,"integrity":true},
            "dependencies":{"flag":false,"nil":null,"num":7,"obj":{},"list":["a","b"]},
            "_npmUser":{"name":42,"email":true}
        }}
    });
    let worker = local_registry(root, "GET /prefix/mint ", body);
    let out = invoke(root, &["view", "mint", "--no-color", "--unicode=false"]);
    assert!(out.status.success(), "{out:?}");
    worker.join().unwrap();
    let expected = concat!(
        "\nmint@1.0.0 | Proprietary | deps: 5 | versions: 1\nx,y\nh,p\n",
        "\nDEPRECATED!! - 1\n\nkeywords: a, true, null\n",
        "\ndist\n.tarball: null\n.shasum: 123\n.integrity: true\n",
        "\ndependencies:\nflag: false, nil: null, num: 7, obj: [object Object], list: a,b\n",
        "\nmaintainers:\n- 1 <x,y>\n\ndist-tags:\nlatest: 1.0.0\npreview: 2\n",
        "\npublished by 42 <true>\n",
    );
    assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
    // definitions.js chooses unicode from LC_ALL before LC_CTYPE and LANG.
    for (locale, warning) in [("C", "!!"), ("en_US.UTF-8", " ⚠️ ")] {
        let out = command(root)
            .env("LC_ALL", locale)
            .env("LC_CTYPE", "C")
            .env("LANG", "C.UTF-8")
            .args(["view", "mint", "--offline", "--no-color"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let actual = String::from_utf8(out.stdout).unwrap();
        assert_eq!(actual, expected.replace("!!", warning));
    }
}

// npm/cli@7acc3775 lib/commands/view.js readJson reads the local root
// directly before interpolating the version or consulting a registry.
#[test]
fn local_view_preserves_raw_read_and_parse_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let file = root.join("package.json");
    let invoke_local = || invoke(root, &["view", ".@1", "--offline", "--json"]);
    let out = invoke_local();
    assert!(!out.status.success());
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let summary = report["error"]["summary"].as_str().unwrap();
    assert_eq!(report["error"]["code"], "ENOENT");
    assert!(summary.starts_with("ENOENT: no such file or directory, open '"));
    assert!(summary.ends_with("package.json'"));
    assert!(String::from_utf8_lossy(&out.stderr).contains("syscall open"));
    fs::create_dir(&file).unwrap();
    let out = invoke_local();
    assert!(!out.status.success());
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let summary = "EISDIR: illegal operation on a directory, read";
    assert_eq!(report["error"]["code"], "EISDIR");
    assert_eq!(report["error"]["summary"], summary);
    assert!(String::from_utf8_lossy(&out.stderr).contains("syscall read"));
    fs::remove_dir(&file).unwrap();

    fs::write(&file, "").unwrap();
    let out = invoke_local();
    assert!(!out.status.success());
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let summary = "Unexpected end of JSON input while parsing empty string";
    assert_eq!(report["error"]["code"], "EJSONPARSE");
    assert_eq!(report["error"]["summary"], summary);
    let expected = format!("JSON.parse {summary}");
    assert!(String::from_utf8_lossy(&out.stderr).contains(&expected));
    let missing = "Invalid package.json, no \"name\" field";
    for (data, message) in [
        ("null", "Cannot read properties of null (reading 'name')"),
        ("[]", missing),
        ("false", missing),
        ("\"\"", missing),
    ] {
        fs::write(&file, data).unwrap();
        let out = invoke_local();
        assert!(!out.status.success());
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"], json!({"summary":message,"detail":""}));
    }
}

// npm/cli@7acc3775 BaseCommand.checkDevEngines and Query's constructor.
// A configured silent loglevel suppresses diagnostics but not JSON errors.
#[test]
fn inspection_errors_use_project_log_level_before_registry_access() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let owner = r#"{"name":"app","devEngines":{"cpu":{"name":"impossible"}}}"#;
    fs::write(root.join("package.json"), owner).unwrap();
    fs::write(root.join(".npmrc"), "json=true\nloglevel=silent\n").unwrap();
    for args in [
        &["view", ".", "--offline"][..],
        &["outdated", "--offline"],
        &["query", ":root", "--offline", "--no-json"],
    ] {
        let out = invoke(root, args);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "EBADDEVENGINES", "{args:?}");
        assert!(out.stderr.is_empty(), "{args:?}: {out:?}");
    }
}
