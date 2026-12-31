//! Test audit against an isolated registry. Every package and advisory is synthetic.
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
fn project(d: &Path) {
    let doc = json!({"lockfileVersion":3,"packages":{
        "":{"name":"private-root","version":"1.0.0","dependencies":{"alias":"npm:example@^1.0.0"},"devDependencies":{"tool":"1.0.0"}},
        "node_modules/alias":{"name":"example","version":"1.2.0","resolved":"https://example.invalid/internal.tgz"},
        "node_modules/alias/node_modules/example":{"version":"1.2.0"},
        "node_modules/example":{"version":"2.0.0"},
        "node_modules/tool":{"version":"1.0.0","dev":true},
        "packages/private":{"name":"local","version":"1.0.0"},
        "node_modules/local":{"link":true,"resolved":"packages/private"}
    }});
    fs::write(d.join("package-lock.json"), doc.to_string()).unwrap();
}

#[test]
fn prerequisites() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    fs::write(d.join(".npmrc"), "registry=http://127.0.0.1:1/").unwrap();
    let out = invoke(d, &["audit"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ENOLOCK"));
    fs::write(
        d.join("package-lock.json"),
        r#"{"lockfileVersion":3,"packages":{"":{}}}"#,
    )
    .unwrap();
    let out = invoke(d, &["audit", "--json"]);
    assert!(out.status.success(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["metadata"]["vulnerabilities"]["total"], 0);
    project(d);
    for (flag, code) in [
        ("--offline", "ENOTCACHED"),
        ("--audit-level=silly", "EUSAGE"),
        ("unsupported", "EUSAGE"),
    ] {
        let out = invoke(d, &["audit", flag]);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(code),
            "{out:?}"
        );
    }
}

fn registry(response: &str, level: &str) -> Output {
    audit_output(response, level, true)
}

fn audit_output(response: &str, level: &str, json: bool) -> Output {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    project(d);
    let original = fs::read(d.join("package-lock.json")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    fs::write(
        d.join(".npmrc"),
        format!(
            "registry=http://{}/mirror/\nfetch-timeout=2000\nfetch-retries=0",
            listener.local_addr().unwrap()
        ),
    )
    .unwrap();
    let response = response.to_owned();
    let worker = std::thread::spawn(move || {
        let stream = loopback::accept(&listener);
        use std::io::{BufRead, BufReader};
        let mut input = BufReader::new(stream);
        let mut header = String::new();
        input.read_line(&mut header).unwrap();
        assert!(header.starts_with("POST /mirror/-/npm/v1/security/advisories/bulk "));
        let mut size = None;
        loop {
            header.clear();
            assert_ne!(input.read_line(&mut header).unwrap(), 0);
            if header == "\r\n" {
                break;
            }
            if let Some(len) = header.to_ascii_lowercase().strip_prefix("content-length: ") {
                size = Some(len.trim().parse::<usize>().unwrap());
            }
        }
        let mut payload = vec![0; size.unwrap()];
        input.read_exact(&mut payload).unwrap();
        let data: Value = serde_json::from_slice(&payload).unwrap();
        assert_eq!(data, json!({"example":["1.2.0","2.0.0"]}));
        write!(input.get_mut(),"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",response.len(),response).unwrap();
    });
    let mut flags = vec!["audit", "--omit=dev", "--audit-level", level];
    if json {
        flags.push("--json");
    }
    let out = invoke(d, &flags);
    assert!(
        !out.stdout.is_empty() || String::from_utf8_lossy(&out.stderr).contains("EAUDIT"),
        "{out:?}"
    );
    worker.join().unwrap();
    assert_eq!(fs::read(d.join("package-lock.json")).unwrap(), original);
    out
}

#[test]
fn bulk_advisory() {
    let fixture=json!({"example":[
        {"id":7,"title":"Fixture advisory","severity":"high","vulnerable_versions":"<2.0.0","url":"https://example.invalid/advisory"},
        {"id":8,"title":"Other versions","severity":"critical","vulnerable_versions":"^3.0.0"}
    ]}).to_string();
    for (level, status) in [("moderate", 1), ("high", 1), ("critical", 0), ("none", 0)] {
        let out = registry(&fixture, level);
        assert_eq!(out.status.code(), Some(status), "{out:?}");
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(result["auditReportVersion"], 2);
        let counts = &result["metadata"]["vulnerabilities"];
        assert_eq!(counts["total"], 1);
        assert_eq!(counts["high"], 1);
        assert_eq!(counts["critical"], 0);
        let item = &result["vulnerabilities"]["example"];
        assert_eq!(item["via"][0]["source"], 7);
        assert_eq!(item["isDirect"], true);
        assert_eq!(
            item["nodes"],
            json!([
                "node_modules/alias",
                "node_modules/alias/node_modules/example"
            ])
        );
    }
}

#[test]
fn malformed_response_is_not_a_clean_report() {
    for response in ["not JSON", "[]", r#"{"example":[{}]}"#] {
        let out = registry(response, "low");
        assert!(!out.status.success());
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "EAUDIT");
        assert!(report.get("metadata").is_none());
        assert!(String::from_utf8_lossy(&out.stderr).contains("EAUDIT"));
    }
}

#[test]
fn audit_fix_dry_run_plans_only_verified_compatible_versions() {
    use std::io::{BufRead, BufReader};
    for (rejected, apply) in [(false, false), (true, false), (false, true), (true, true)] {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        let root = json!({"name":"app","version":"1.0.0","dependencies":{"alias":"npm:example@~1.0.0","pinned":"1.0.0"}});
        let lock = json!({"lockfileVersion":3,"packages":{"":root,"node_modules/alias":{"name":"example","version":"1.0.0"},"node_modules/pinned":{"version":"1.0.0"}}});
        fs::write(d.join("package-lock.json"), lock.to_string()).unwrap();
        fs::write(d.join("package.json"), root.to_string()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        fs::write(
            d.join(".npmrc"),
            format!(
                "registry=http://{}/\nfetch-timeout=3000\nfetch-retries=0",
                listener.local_addr().unwrap()
            ),
        )
        .unwrap();
        let worker = std::thread::spawn(move || {
            let mut versions = json!({});
            for v in ["1.0.0", "1.0.1", "1.0.2", "1.0.3", "1.1.0", "2.0.0"] {
                versions[v] = json!({"name":"example","version":v});
            }
            versions["1.0.2"]["dist"] = json!({"tarball":format!("http://{}/example.tgz",listener.local_addr().unwrap()),"shasum":"0123456789abcdef0123456789abcdef01234567"});
            versions["1.0.3"]["dependencies"] = json!({"other":"1.0.0"});
            let pack = json!({"name":"example","versions":versions,"dist-tags":{"latest":"2.0.0"}});
            let advisory = json!({"id":13,"title":"Synthetic","severity":"high","vulnerable_versions":"<=1.0.1"});
            let initial = json!({"example":[advisory],"pinned":[advisory]});
            let mut checked = json!({"pinned":[advisory]});
            if rejected {
                checked["example"] = json!([{"id":14,"title":"Another advisory","severity":"low","vulnerable_versions":"1.0.2"}]);
            }
            for (version, response) in [
                (Some("1.0.0"), initial),
                (None, pack),
                (Some("1.0.2"), checked),
            ] {
                let stream = loopback::accept(&listener);
                let mut input = BufReader::new(stream);
                let mut line = String::new();
                input.read_line(&mut line).unwrap();
                let request = if version.is_some() {
                    "POST /-/npm/v1/security/advisories/bulk "
                } else {
                    "GET /example "
                };
                assert!(line.starts_with(request), "{line}");
                let mut size = 0;
                loop {
                    line.clear();
                    assert_ne!(input.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(len) = line.to_ascii_lowercase().strip_prefix("content-length: ") {
                        size = len.trim().parse::<usize>().unwrap();
                    }
                }
                if let Some(version) = version {
                    let mut bytes = vec![0; size];
                    input.read_exact(&mut bytes).unwrap();
                    let body: Value = serde_json::from_slice(&bytes).unwrap();
                    assert_eq!(body, json!({"example":[version],"pinned":["1.0.0"]}));
                }
                let body = response.to_string();
                write!(
                    input.get_mut(),
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let out = invoke(
            d,
            &[
                "audit",
                "fix",
                if apply {
                    "--package-lock-only"
                } else {
                    "--dry-run"
                },
                "--json",
            ],
        );
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(!out.stdout.is_empty(), "{out:?}");
        let summary: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            summary["changed"],
            if rejected { 0 } else { 1 },
            "{summary}"
        );
        assert_eq!(summary["audit"]["auditReportVersion"], 2);
        assert_eq!(
            summary["audit"]["metadata"]["vulnerabilities"]["total"],
            if rejected { 2 } else { 1 }
        );
        assert_eq!(
            summary["audit"]["vulnerabilities"]["pinned"]["fixAvailable"],
            false
        );
        if !rejected {
            let change = &summary["change"][0];
            assert_eq!(change["from"]["name"], "alias");
            assert_eq!(change["from"]["version"], "1.0.0");
            assert_eq!(change["to"]["version"], "1.0.2");
        }
        assert!(!d.join("node_modules").exists());
        assert_eq!(
            fs::read_to_string(d.join("package.json")).unwrap(),
            root.to_string()
        );
        let saved = fs::read_to_string(d.join("package-lock.json")).unwrap();
        if apply && !rejected {
            let next: Value = serde_json::from_str(&saved).unwrap();
            let alias = &next["packages"]["node_modules/alias"];
            assert_eq!(alias["version"], "1.0.2");
            assert_eq!(alias["name"], "example");
            assert!(alias["resolved"].as_str().unwrap().ends_with("example.tgz"));
            assert!(alias["integrity"].as_str().unwrap().starts_with("sha1-"));
            assert_eq!(next["packages"]["node_modules/pinned"]["version"], "1.0.0");
        } else {
            assert_eq!(saved, lock.to_string());
        }
        worker.join().unwrap();
    }
}

// Regression for npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js:854.
// Isolate the release-age decision from NYC's bundled dependency graph.
#[test]
fn release_age_blocks_repair_once() {
    use std::io::{BufRead, BufReader};
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let root = json!({"dependencies":{"mkdirp":"^0.5.1"}});
    let lock = json!({"lockfileVersion":3,"packages":{
        "":root,"node_modules/mkdirp":{"version":"0.5.1"}
    }});
    let path = d.join("package-lock.json");
    fs::write(&path, lock.to_string()).unwrap();
    fs::write(d.join("package.json"), root.to_string()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    fs::write(
        d.join(".npmrc"),
        format!("registry=http://{addr}/\nbefore=2020-01-01\nfetch-retries=0\nfetch-timeout=3000"),
    )
    .unwrap();
    let worker = std::thread::spawn(move || {
        let advisory = json!({"id":1,"severity":"low","vulnerable_versions":"<0.5.5"});
        let pack = json!({
            "name":"mkdirp","dist-tags":{"latest":"0.5.5"},
            "versions":{
                "0.5.1":{"name":"mkdirp","version":"0.5.1"},
                "0.5.5":{"name":"mkdirp","version":"0.5.5"}
            },
            "time":{"0.5.1":"2015-05-14T02:27:01.553Z","0.5.5":"2020-04-03T17:12:26.436Z"}
        });
        for response in [json!({"mkdirp":[advisory]}), pack] {
            let stream = loopback::accept(&listener);
            let mut input = BufReader::new(stream);
            let mut size = 0;
            loop {
                let mut line = String::new();
                assert_ne!(input.read_line(&mut line).unwrap(), 0);
                if line.trim().is_empty() {
                    break;
                }
                if let Some(s) = line.to_lowercase().strip_prefix("content-length:") {
                    size = s.trim().parse().unwrap();
                }
            }
            input.read_exact(&mut vec![0; size]).unwrap();
            let body = response.to_string();
            let headers = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close";
            let reply = format!("{headers}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            input.get_mut().write_all(reply.as_bytes()).unwrap();
        }
    });
    let out = invoke(d, &["audit", "fix", "--dry-run", "--json"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    let message = "A fix for mkdirp is available (mkdirp@0.5.5) but was published after";
    assert_eq!(stderr.matches(message).count(), 1, "{stderr}");
    assert!(stderr.contains("release-age cutoff (2020-01-01)"));
    assert!(stderr.contains("To install it, add \"mkdirp\" to min-release-age-exclude"));
    assert_eq!(stderr.matches("1 package(s) left at").count(), 1);
    assert!(stderr.contains("newer than the release-age cutoff: mkdirp."));
    let summary: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(summary["changed"], 0);
    let detail = &summary["audit"]["vulnerabilities"]["mkdirp"];
    assert_eq!(detail["fixBlockedByReleaseAge"]["version"], "0.5.5");
    assert_eq!(fs::read_to_string(path).unwrap(), lock.to_string());
    worker.join().unwrap();
}

// npm/cli test/lib/utils/reify-output.js:287,301. The same synthetic
// advisory fails a dedicated audit, but only informs an explicit install.
fn low_advisory() -> Value {
    json!({"example":[{
        "id":17,"title":"Synthetic advisory","severity":"low",
        "vulnerable_versions":"<2.0.0","url":"https://example.invalid/17"
    }]})
}

#[test]
fn audit_sets_exit_status() {
    for json in [true, false] {
        let output = audit_output(&low_advisory().to_string(), "low", json);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        if json {
            let data: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(data["metadata"]["vulnerabilities"]["low"], 1);
        } else {
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 low severity vulnerability")
            );
        }
    }
}

#[path = "support/registry.rs"]
mod loopback;

#[test]
fn install_keeps_success_status() {
    for json in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        fs::write(
            root.join(".npmrc"),
            format!("registry={base}\naudit-level=low\nfetch-retries=0\nfetch-timeout=3000\n"),
        )
        .unwrap();
        fs::create_dir(root.join("dep")).unwrap();
        fs::write(
            root.join("dep/package.json"),
            r#"{"name":"example","version":"1.2.0"}"#,
        )
        .unwrap();
        let pack = invoke(root, &["pack", "./dep", "--ignore-scripts", "--offline"]);
        assert!(pack.status.success(), "{pack:?}");
        let bytes = fs::read(root.join("example-1.2.0.tgz")).unwrap();
        let digest = modpkg_ssri::from_data(&bytes, "sha512")
            .unwrap()
            .to_string();
        let sri = modpkg_ssri::Integrity::parse(&digest).unwrap();
        modpkg_cacache::write(&root.join("cache/_cacache"), &sri, &bytes).unwrap();
        let pkg = json!({"name":"root","version":"1.0.0","dependencies":{"example":"1.2.0"}});
        let lock = json!({"lockfileVersion":3,"requires":true,"packages":{
            "":pkg,"node_modules/example":{
                "version":"1.2.0","integrity":digest,
                "resolved":format!("{base}example/-/example-1.2.0.tgz")
            }
        }});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        let worker = loopback::serve(listener, vec![("200 OK", low_advisory())]);
        let mut args = vec![
            "install",
            "--ignore-scripts",
            "--audit",
            "--registry",
            &base,
        ];
        if json {
            args.push("--json");
        }
        let output = invoke(root, &args);
        assert!(output.status.success(), "{output:?}");
        let requests = worker.join().unwrap();
        assert_eq!(requests[0].0, "POST /-/npm/v1/security/advisories/bulk");
        assert_eq!(requests[0].1, json!({"example":["1.2.0"]}));
        if json {
            let data: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(data["audit"]["vulnerabilities"]["low"], 1);
        } else {
            assert!(String::from_utf8_lossy(&output.stdout).contains("found 1 vulnerability"));
        }
    }
}

#[test]
fn calculated_parent_report_uses_published_constraints() {
    for (spec, affected) in [("1.0.0", true), ("^1.0.0", false)] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let manifest = json!({"name":"fixture","dependencies":{"parent":"1.0.0"}});
        let lock = json!({"lockfileVersion":3,"packages":{
            "":manifest,
            "node_modules/parent":{"version":"1.0.0","dependencies":{"child":"1.0.0"}},
            "node_modules/child":{"version":"1.0.0"}
        }});
        fs::write(root.join("package.json"), manifest.to_string()).unwrap();
        let path = root.join("package-lock.json");
        fs::write(&path, lock.to_string()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        fs::write(
            root.join(".npmrc"),
            format!("registry=http://{addr}/\nfetch-retries=0\nfetch-timeout=3000"),
        )
        .unwrap();
        let bulk = json!({"child":[{
            "id":12,"title":"Fixture","severity":"high","vulnerable_versions":"<1.1.0"
        }]});
        let child = json!({"name":"child","versions":{
            "1.0.0":{"name":"child","version":"1.0.0"},
            "1.1.0":{"name":"child","version":"1.1.0"}
        }});
        let parent = json!({"name":"parent","versions":{
            "1.0.0":{"name":"parent","version":"1.0.0","dependencies":{"child":spec}}
        }});
        let server = loopback::serve(
            listener,
            vec![("200 OK", bulk), ("200 OK", child), ("200 OK", parent)],
        );
        let out = invoke(root, &["audit", "--json"]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        let entries = &result["vulnerabilities"];
        assert_eq!(entries.get("parent").is_some(), affected, "{result}");
        assert_eq!(entries["child"]["fixAvailable"], !affected);
        if affected {
            assert_eq!(entries["parent"]["via"], json!(["child"]));
            assert_eq!(entries["child"]["effects"], json!(["parent"]));
        }
        assert_eq!(fs::read_to_string(path).unwrap(), lock.to_string());
        let requests = server.join().unwrap();
        assert_eq!(requests[0].0, "POST /-/npm/v1/security/advisories/bulk");
        assert_eq!(requests[1].0, "GET /child");
        assert_eq!(requests[2].0, "GET /parent");
    }
}

#[test]
fn workspace_bulk_requests_filter_the_virtual_inventory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = json!({"name":"project","workspaces":["packages/*"],
        "dependencies":{"root-only":"1.0.0"}});
    let mut packages = json!({
        "":manifest,
        "node_modules/root-only":{"version":"1.0.0"},
        "node_modules/shared":{"version":"1.0.0"},
        "node_modules/other":{"version":"2.0.0"}
    });
    for (name, deps) in [
        ("a", json!({"shared":"1.0.0"})),
        ("b", json!({"shared":"1.0.0","other":"2.0.0"})),
        ("empty", json!({})),
    ] {
        let path = format!("packages/{name}");
        fs::create_dir_all(root.join(&path)).unwrap();
        let member = json!({"name":name,"version":"1.0.0","dependencies":deps});
        fs::write(root.join(&path).join("package.json"), member.to_string()).unwrap();
        packages[format!("node_modules/{name}")] = json!({"link":true,"resolved":path});
        packages[path] = member;
    }
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    let lock = json!({"lockfileVersion":3,"packages":packages}).to_string();
    fs::write(root.join("package-lock.json"), &lock).unwrap();
    for (cwd, args, expected) in [
        ("", vec!["-w", "a"], json!({"shared":["1.0.0"]})),
        ("packages/a", vec![], json!({"shared":["1.0.0"]})),
        ("", vec!["--no-workspaces"], json!({"root-only":["1.0.0"]})),
        (
            "",
            vec!["-w", "a", "--include-workspace-root"],
            json!({"root-only":["1.0.0"],"shared":["1.0.0"]}),
        ),
        (
            "",
            vec!["--workspaces"],
            json!({"other":["2.0.0"],"shared":["1.0.0"]}),
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let registry = format!("--registry=http://{}/", listener.local_addr().unwrap());
        let server = loopback::serve(listener, vec![("200 OK", json!({}))]);
        let mut cmd = vec!["audit", "--json", &registry];
        cmd.extend(args);
        let out = invoke(&root.join(cwd), &cmd);
        assert!(out.status.success(), "{out:?}");
        let requests = server.join().unwrap();
        assert_eq!(requests[0].1, expected, "{cmd:?}");
    }
    let out = invoke(
        root,
        &[
            "audit",
            "-w",
            "empty",
            "--json",
            "--registry=http://127.0.0.1:9/",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        lock
    );
}

// npm/cli 7acc3775 test/lib/commands/audit.js "audit fix no package lock":
// execCommandClass first validates the developer environment of the owner.
#[test]
fn developer_engines_precede_missing_lock_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let owner = r#"{"name":"app","devEngines":{"cpu":{"name":"impossible"}}}"#;
    fs::write(d.join("package.json"), owner).unwrap();
    for args in [
        &["audit", "--offline"][..],
        &["audit", "fix", "--offline", "--dry-run"],
        &["audit", "fix", "--offline", "--no-package-lock"],
    ] {
        let out = invoke(d, args);
        assert_eq!(out.status.code(), Some(1), "{args:?} {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("mod error code EBADDEVENGINES"), "{err}");
        assert!(!d.join("package-lock.json").exists());
        assert_eq!(fs::read_to_string(d.join("package.json")).unwrap(), owner);
    }
}

// npm/cli@7acc3775 lib/utils/error-message.js ENOLOCK includes the
// original load-virtual.js message in detail, separate from the summary.
#[test]
fn audit_preserves_the_lock_error_for_project_json_and_terminal_output() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
    fs::write(root.join(".npmrc"), "json=true\n").unwrap();
    let out = invoke(root, &["audit", "--offline", "--no-color"]);
    assert!(!out.status.success());
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let summary = "This command requires an existing lockfile.";
    let original = "Original error: loadVirtual requires existing package-lock.json file";
    let detail = format!("Try creating one first with: mod i --package-lock-only\n{original}");
    assert_eq!(report["error"]["code"], "ENOLOCK");
    assert_eq!(report["error"]["summary"], summary);
    assert_eq!(report["error"]["detail"], detail);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("mod error code ENOLOCK"), "{err}");
    for line in std::iter::once(summary).chain(detail.lines()) {
        let expected = format!("mod error audit {line}");
        assert!(err.contains(&expected), "{err}");
    }
    let plain = invoke(root, &["audit", "--offline", "--no-json"]);
    assert!(!plain.status.success());
    assert!(plain.stdout.is_empty(), "{plain:?}");
    assert!(!root.join("package-lock.json").exists());
}
