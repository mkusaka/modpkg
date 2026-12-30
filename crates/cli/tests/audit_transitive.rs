//! Synthetic loopback ports of npm/cli Arborist audit.js:168,232 via the CLI.
use modpkg_libnpmpack::{Options, Package};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::Command,
    time::Duration,
};

fn archive(root: &Path, pkg: &Value) -> Vec<u8> {
    let dir = root.join("fixture");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    let opts = Options {
        dry_run: true,
        ignore_scripts: true,
        foreground: false,
        destination: root.into(),
        workspace_prefix: None,
        global_ignore_file: None,
    };
    Package::load(&dir)
        .unwrap()
        .archive(&opts, &[])
        .unwrap()
        .data
}

fn serve(
    server: TcpListener,
    replies: HashMap<String, Vec<u8>>,
    bulk: Value,
    reject: bool,
) -> std::thread::JoinHandle<Vec<Value>> {
    std::thread::spawn(move || {
        let mut payloads = vec![];
        for stream in server.incoming() {
            let stream = stream.unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut head = String::new();
            if reader.read_line(&mut head).unwrap() == 0 {
                break;
            }
            let mut length = 0;
            loop {
                let mut header = String::new();
                assert_ne!(reader.read_line(&mut header).unwrap(), 0);
                if header == "\r\n" {
                    break;
                }
                let header = header.to_ascii_lowercase();
                assert!(!header.starts_with("authorization:"));
                if let Some(s) = header.strip_prefix("content-length: ") {
                    length = s.trim().parse().unwrap();
                }
            }
            let route = head.split_whitespace().nth(1).unwrap();
            let body = if route == "/-/npm/v1/security/advisories/bulk" {
                let mut data = vec![0; length];
                reader.read_exact(&mut data).unwrap();
                payloads.push(serde_json::from_slice::<Value>(&data).unwrap());
                if payloads.len() == 1 {
                    bulk.to_string().into_bytes()
                } else if reject {
                    json!({"b":[{"id":3,"severity":"low","vulnerable_versions":"*"}]})
                        .to_string()
                        .into_bytes()
                } else {
                    b"{}".to_vec()
                }
            } else {
                assert!(head.starts_with("GET "));
                replies.get(route).expect("unknown request").clone()
            };
            let out = reader.get_mut();
            write!(
                out,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            out.write_all(&body).unwrap();
        }
        payloads
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Case {
    Preview,
    Lock,
    Apply,
    Rejected,
    WrongIdentity,
    MissingDigest,
    TooNew,
    Multiple,
    Mixed,
    MixedRejected,
}

fn command(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (key, _) in std::env::vars_os() {
        let lower = key.to_string_lossy().to_ascii_lowercase();
        if lower.starts_with("npm_config_") {
            cmd.env_remove(key);
        }
    }
    cmd.current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_cache", root.join("cache"))
        .env("NO_PROXY", "*");
    cmd
}

fn exercise(case: Case) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = server.local_addr().unwrap();
    let registry = format!("http://{addr}/");
    let nested = matches!(case, Case::Lock | Case::Apply);
    let spec = if nested { "^1.0.0" } else { "~1.0.0" };
    let old = if nested { "1.2.0" } else { "1.0.2" };
    let fixed = if nested { "1.0.0" } else { "1.0.1" };
    let mixed = matches!(case, Case::Mixed | Case::MixedRejected);
    let multiple = mixed || case == Case::Multiple;
    let mut pkg = json!({"name":"root","version":"1.0.0","devDependencies":{"a":"^1.0.0"}});
    if mixed {
        pkg["devDependencies"]["d"] = json!("^1.0.0");
    }
    let mut lock = json!({"name":"root","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{"":pkg}});
    let mut packs = json!({
        "a":{"1.0.0":{"dependencies":{"b":spec}}},
        "b":{(fixed):{},(old):{}}
    });
    let mut bulk = if nested {
        packs["b"][old]["dependencies"] = json!({"c":"^1.0.0"});
        packs["c"] = json!({"1.0.0":{}});
        json!({"c":[{"id":2,"severity":"moderate","vulnerable_versions":"<2.0.0"}]})
    } else {
        packs["b"]["1.1.0"] = json!({});
        packs["a"]["1.1.0"] = json!({"dependencies":{"b":"~1.1.0"}});
        json!({"b":[{"id":1,"severity":"low","vulnerable_versions":">=1.0.2 <1.1.0"}]})
    };
    if multiple {
        if !mixed {
            packs["a"]["1.0.0"]["dependencies"]["d"] = json!("^1.0.0");
        }
        packs["d"] = json!({"1.0.0":{},"1.0.1":{}});
        bulk["d"] = json!([{"id":4,"severity":"low","vulnerable_versions":"1.0.0"}]);
    }
    let mut replies = HashMap::new();
    for (name, versions) in packs.as_object_mut().unwrap() {
        let mut times = json!({});
        for (version, manifest) in versions.as_object_mut().unwrap() {
            manifest["name"] = json!(name);
            manifest["version"] = json!(version);
            let data = archive(root, manifest);
            let path = format!("/{name}/-/{name}-{version}.tgz");
            let url = format!("http://{addr}{path}");
            let pin = modpkg_ssri::from_data(&data, "sha512").unwrap().to_string();
            let mut installed = manifest.clone();
            installed["dev"] = json!(true);
            installed["resolved"] = json!(url);
            installed["integrity"] = json!(pin);
            let pinned = if name == "b" { old } else { "1.0.0" };
            if version == pinned {
                lock["packages"][format!("node_modules/{name}")] = installed;
            }
            manifest["dist"] = json!({"tarball":url,"integrity":pin});
            times[version] = json!("2020-01-01T00:00:00.000Z");
            if name == "b" && version == fixed {
                match case {
                    Case::WrongIdentity => manifest["name"] = json!("other"),
                    Case::MissingDigest => manifest["dist"]["integrity"] = Value::Null,
                    Case::TooNew => times[version] = json!("2024-01-01T00:00:00.000Z"),
                    _ => {}
                }
            }
            replies.insert(path, data);
        }
        let pack = json!({"name":name,"versions":versions,"time":times});
        replies.insert(format!("/{name}"), pack.to_string().into_bytes());
    }
    let path = root.join("package-lock.json");
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(&path, lock.to_string()).unwrap();
    let reject = matches!(case, Case::Rejected | Case::MixedRejected);
    let worker = serve(server, replies, bulk, reject);
    let mut cmd = command(root);
    cmd.args(["audit", "fix", "--json", "--fetch-retries=0", "--registry"])
        .arg(registry);
    if case == Case::Preview {
        cmd.arg("--dry-run");
    } else if case == Case::TooNew {
        cmd.arg("--before=2022-01-01");
    } else if case != Case::Apply {
        cmd.arg("--package-lock-only");
    }
    let out = cmd.output().unwrap();
    drop(TcpStream::connect(addr).unwrap());
    let payloads = worker.join().unwrap();
    // Report early CLI errors even when the registry saw no bulk request.
    let first = payloads
        .first()
        .unwrap_or_else(|| panic!("no audit bulk request: {out:?}"));
    assert_eq!(first["b"], json!([old]));
    if !matches!(
        case,
        Case::Preview | Case::Lock | Case::Apply | Case::Multiple | Case::Mixed
    ) {
        assert!(!out.status.success(), "{out:?}");
        let expected = match case {
            Case::Rejected | Case::MixedRejected => "transitive repair failed recheck",
            Case::MissingDigest => "EINTEGRITY",
            Case::WrongIdentity => "EMANIFESTMISMATCH",
            Case::TooNew => "EAUDIT",
            _ => unreachable!(),
        };
        let mut message = out.stderr;
        message.extend(out.stdout);
        let message = String::from_utf8_lossy(&message);
        assert!(message.contains(expected), "{message}");
        assert_eq!(fs::read_to_string(path).unwrap(), lock.to_string());
        assert!(!root.join("node_modules").exists());
        return;
    }
    assert!(out.status.success(), "{out:?}");
    assert_eq!(payloads.len(), 2);
    let mut expected = json!({"a":["1.0.0"],"b":[fixed]});
    if multiple {
        expected["d"] = json!(["1.0.1"]);
    }
    assert_eq!(payloads[1], expected);
    let summary: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(summary["changed"], if multiple { 2 } else { 1 });
    let changes = summary["change"].as_array().unwrap();
    let b = changes
        .iter()
        .find(|row| row["from"]["name"] == "b")
        .unwrap();
    assert_eq!(b["from"]["version"], old);
    assert_eq!(b["to"]["version"], fixed);
    if nested {
        assert_eq!(summary["remove"][0]["name"], "c");
    }
    assert_eq!(summary["removed"], u8::from(nested));
    assert_eq!(summary["audit"]["vulnerabilities"], json!({}));
    if case == Case::Preview {
        assert_eq!(fs::read_to_string(path).unwrap(), lock.to_string());
    } else {
        let data: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let packages = &data["packages"];
        assert_eq!(packages["node_modules/a"]["version"], "1.0.0");
        assert_eq!(packages["node_modules/b"]["version"], fixed);
        if multiple {
            assert_eq!(packages["node_modules/d"]["version"], "1.0.1");
        }
        assert!(packages.get("node_modules/c").is_none());
        if case == Case::Apply {
            let hidden_path = root.join("node_modules/.package-lock.json");
            let bytes = fs::read(hidden_path).unwrap();
            let hidden: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(
                hidden["packages"]["node_modules/b"],
                packages["node_modules/b"]
            );
            assert!(!root.join("node_modules/c").exists());
            return;
        }
    }
    assert!(!root.join("node_modules").exists());
}

#[test]
fn preview_uses_the_older_in_range_candidate_without_writes() {
    exercise(Case::Preview);
}

#[test]
fn lock_only_retires_the_affected_child() {
    exercise(Case::Lock);
}

#[test]
fn reification_installs_the_repaired_graph() {
    exercise(Case::Apply);
}

#[test]
fn recheck_and_manifest_failures_leave_the_lock_untouched() {
    for case in [Case::Rejected, Case::WrongIdentity, Case::MissingDigest] {
        exercise(case);
    }
}

#[test]
fn repair_respects_release_cutoff() {
    exercise(Case::TooNew);
}

#[test]
fn independent_transitive_repairs_share_one_verification() {
    exercise(Case::Multiple);
}

#[test]
fn mixed_direct_and_transitive_repairs_commit_together() {
    exercise(Case::Mixed);
    exercise(Case::MixedRejected);
}

// npm/cli workspaces/arborist/test/arborist/audit.js:69. Both workspaces
// initially share a child but have separate copies of its parent.
#[test]
fn selected_workspace_repair_preserves_the_other_members_resolution() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let registry = format!("http://{addr}/");
    let pkg = json!({
        "name":"root","version":"1.0.0","workspaces":["packages/*"],"dependencies":{"p":"1"}
    });
    let mut packages = json!({"":pkg});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    for name in ["a", "b"] {
        let member = json!({"name":name,"version":"1.2.3","dependencies":{"p":"^0.5.0"}});
        let loc = format!("packages/{name}");
        let dir = root.join(&loc);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), member.to_string()).unwrap();
        packages[format!("node_modules/{name}")] = json!({"link":true,"resolved":loc});
        packages[loc] = member;
    }
    let mut replies = HashMap::new();
    let mut histories = json!({
        "p":{
            "0.5.0":{"dependencies":{"c":"0.0.8"}},
            "0.5.5":{"dependencies":{"c":"^1.2.5"}},
            "1.0.0":{}
        },
        "c":{"0.0.8":{},"1.2.5":{}}
    });
    for (name, versions) in histories.as_object_mut().unwrap() {
        for (version, manifest) in versions.as_object_mut().unwrap() {
            manifest["name"] = json!(name);
            manifest["version"] = json!(version);
            let data = archive(root, manifest);
            let path = format!("/{name}/-/{name}-{version}.tgz");
            let url = format!("http://{addr}{path}");
            let pin = modpkg_ssri::from_data(&data, "sha512").unwrap().to_string();
            let mut installed = manifest.clone();
            installed["resolved"] = json!(url);
            installed["integrity"] = json!(pin);
            match version.as_str() {
                "1.0.0" => packages["node_modules/p"] = installed,
                "0.0.8" => packages["node_modules/c"] = installed,
                "0.5.0" => {
                    packages["packages/a/node_modules/p"] = installed.clone();
                    packages["packages/b/node_modules/p"] = installed;
                }
                _ => {}
            }
            manifest["dist"] = json!({"tarball":url,"integrity":pin});
            replies.insert(path, data);
        }
        let pack = json!({"name":name,"versions":versions});
        replies.insert(format!("/{name}"), pack.to_string().into_bytes());
    }
    let path = root.join("package-lock.json");
    let lock = json!({"lockfileVersion":3,"requires":true,"packages":packages});
    fs::write(&path, lock.to_string()).unwrap();
    let bulk = json!({"c":[{"id":1,"severity":"low","vulnerable_versions":"<0.2.1"}]});
    let worker = serve(listener, replies, bulk, false);
    let initial = command(root)
        .args(["ci", "--no-audit", "--ignore-scripts", "--registry"])
        .arg(&registry)
        .output()
        .unwrap();
    assert!(initial.status.success(), "{initial:?}");
    let untouched = root.join("packages/a/node_modules/p/package.json");
    let original = fs::read(&untouched).unwrap();
    let out = command(root)
        .args(["audit", "fix", "--json", "-w", "b", "--registry"])
        .arg(&registry)
        .output()
        .unwrap();
    drop(TcpStream::connect(addr).unwrap());
    let payloads = worker.join().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        payloads,
        [
            json!({"p":["0.5.0"],"c":["0.0.8"]}),
            json!({"p":["0.5.5"],"c":["1.2.5"]})
        ]
    );
    assert_eq!(fs::read(untouched).unwrap(), original);
    for path in [path, root.join("node_modules/.package-lock.json")] {
        let lock: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let packages = &lock["packages"];
        assert_eq!(packages["node_modules/p"]["version"], "1.0.0");
        assert_eq!(packages["node_modules/c"]["version"], "0.0.8");
        for (name, version) in [("a", "0.5.0"), ("b", "0.5.5")] {
            let loc = format!("packages/{name}/node_modules/p");
            assert_eq!(packages[&loc]["version"], version);
            let bytes = fs::read(root.join(loc).join("package.json")).unwrap();
            let manifest: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(manifest["version"], version);
        }
    }
}

#[test]
fn implicit_workspace_repair_cannot_replace_an_excluded_members_hoisted_copy() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = server.local_addr().unwrap();
    let pkg = json!({"name":"root","workspaces":["packages/*"]});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let mut packages = json!({"":pkg,"node_modules/shared":{"version":"1.0.0"}});
    for name in ["a", "b"] {
        let loc = format!("packages/{name}");
        let dir = root.join(&loc);
        fs::create_dir_all(&dir).unwrap();
        let member = json!({"name":name,"version":"1.2.3","dependencies":{"shared":"^1.0.0"}});
        fs::write(dir.join("package.json"), member.to_string()).unwrap();
        packages[format!("node_modules/{name}")] = json!({"link":true,"resolved":loc});
        packages[loc] = member;
    }
    let path = root.join("package-lock.json");
    let lock = json!({"lockfileVersion":3,"requires":true,"packages":packages});
    fs::write(&path, lock.to_string()).unwrap();
    let digest = modpkg_ssri::from_data(b"unused", "sha512").unwrap();
    let pack = json!({"name":"shared","versions":{
        "1.0.0":{"name":"shared","version":"1.0.0"},
        "1.0.1":{"name":"shared","version":"1.0.1","dist":{
            "integrity":digest.to_string(),
            "tarball":format!("http://{addr}/shared/-/shared-1.0.1.tgz")
        }}
    }});
    let replies = HashMap::from([("/shared".into(), pack.to_string().into_bytes())]);
    let bulk = json!({"shared":[{"id":1,"severity":"low","vulnerable_versions":"1.0.0"}]});
    let worker = serve(server, replies, bulk, false);
    let member = root.join("packages/b");
    let out = command(root)
        .current_dir(&member)
        .args(["audit", "fix", "--package-lock-only", "--registry"])
        .arg(format!("http://{addr}/"))
        .output()
        .unwrap();
    drop(TcpStream::connect(addr).unwrap());
    let payloads = worker.join().unwrap();
    assert!(!out.status.success(), "{out:?}");
    let message = String::from_utf8_lossy(&out.stderr);
    assert!(message.contains("unselected dependency"), "{message}");
    assert_eq!(payloads, [json!({"shared":["1.0.0"]})]);
    assert_eq!(fs::read_to_string(path).unwrap(), lock.to_string());
    assert!(!member.join("package-lock.json").exists());
    assert!(!root.join("node_modules").exists());
}
