//! npm/cli test/lib/commands/unpublish.js. Every request goes to an isolated loopback registry.
#[path = "support/registry.rs"]
mod registry;
use serde_json::{Value, json};
use std::{fs, net::TcpListener, path::Path, process::Command};
const PKG: &str = "test-package";
const SPEC: &str = "test-package@1.0.0";
fn write(dir: &Path, manifest: Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
}
fn single(name: &str, version: &str) -> Value {
    json!({"name":name,"_rev":"1-old","versions":{(version):{"name":name,"version":version}},"dist-tags":{"latest":version}})
}
fn isolated_command(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    cmd.current_dir(dir).env_clear();
    // Keep Winsock's platform directories available in the isolated child.
    #[cfg(windows)]
    for key in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd
}
fn invoke(
    dir: &Path,
    args: &[&str],
    replies: Vec<Value>,
    ok: bool,
) -> (String, Vec<(String, Value)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let replies = replies
        .iter()
        .map(|r| {
            (
                "200 OK",
                serde_json::from_str(&r.to_string().replace("REGISTRY/", &url)).unwrap(),
            )
        })
        .collect();
    let server = registry::serve(listener, replies);
    let mut cmd = isolated_command(dir);
    let out = cmd
        .env("npm_config_userconfig", dir.join("user.npmrc"))
        .env("npm_config_globalconfig", dir.join("global.npmrc"))
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("NO_PROXY", "*")
        .args(["unpublish", "--registry", &url, "--fetch-retries=0"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?} {out:?}");
    (
        String::from_utf8(if ok { out.stdout } else { out.stderr })
            .unwrap()
            .replace("\r\n", "\n"),
        server.join().unwrap(),
    )
}
#[test]
fn argument_and_manifest_errors() {
    let d = tempfile::tempdir().unwrap();
    for (args, msg) in [
        (vec!["--force"], "EUSAGE"),
        (
            vec!["@npmcli/unpublish-test"],
            "Refusing to delete entire project",
        ),
        (vec!["a", "b"], "EUSAGE"),
        (vec!["a@>1.0.0"], "single version"),
        (vec!["a@latest"], "single version"),
    ] {
        let (err, _) = invoke(d.path(), &args, vec![], false);
        assert!(err.contains(msg), "{args:?} {err}");
    }
    fs::write(d.path().join("package.json"), "{ not valid json ]").unwrap();
    for (spec, message) in [
        ("a@latest", "single version"),
        ("a@^1", "single version"),
        (PKG, "Refusing to delete entire project"),
    ] {
        let (err, requests) = invoke(d.path(), &[spec, "--dry-run"], vec![], false);
        assert!(err.contains(message), "{err}");
        assert!(!err.contains("Invalid package.json"), "{err}");
        assert!(requests.is_empty());
    }
    for args in [vec!["--force"], vec![PKG, "--force"]] {
        let (err, _) = invoke(d.path(), &args, vec![], false);
        assert!(err.contains("Invalid package.json"), "{err}");
    }
    write(d.path(), json!({"name":PKG}));
    assert!(
        invoke(d.path(), &[], vec![], false)
            .0
            .contains("Refusing to delete entire project")
    );
}
#[test]
fn last_and_missing_versions() {
    let d = tempfile::tempdir().unwrap();
    let mut doc = single(PKG, "1.0.0");
    let (err, _) = invoke(d.path(), &[SPEC], vec![doc.clone()], false);
    assert!(
        err.contains("Refusing to delete the last version of the package"),
        "{err}"
    );
    doc.as_object_mut().unwrap().remove("versions");
    for packument in [doc, json!({"name":PKG,"_rev":"1-old","versions":{}})] {
        for args in [vec![SPEC], vec![SPEC, "--force"]] {
            let (err, req) = invoke(d.path(), &args, vec![packument.clone()], false);
            assert_eq!(req.len(), 1);
            assert_eq!(req[0].0, "GET /test-package?write=true");
            assert!(
                err.contains("the registry returned no versions for test-package"),
                "{err}"
            );
        }
    }
}
#[test]
fn forced_project_from_manifest() {
    let d = tempfile::tempdir().unwrap();
    for manifest in [json!({"name":PKG,"version":"1.0.0"}), json!({"name":PKG})] {
        write(d.path(), manifest);
        let (out, req) = invoke(
            d.path(),
            &["--force"],
            vec![single(PKG, "1.0.0"), single(PKG, "1.0.0"), json!({})],
            true,
        );
        assert_eq!(out, "- test-package\n");
        assert_eq!(req[0].0, "GET /test-package?write=true");
        assert_eq!(req[1].0, req[0].0);
        assert_eq!(req[2].0, "DELETE /test-package/-rev/1-old");
    }
}
#[test]
fn dry_run_and_silent() {
    let d = tempfile::tempdir().unwrap();
    let mut doc = single(PKG, "1.0.0");
    doc["versions"]["1.0.1"] =
        json!({"dist":{"tarball":"REGISTRY/test-package/-/test-package-1.0.1.tgz"}});
    doc["dist-tags"]["latest"] = "1.0.1".into();
    let (out, req) = invoke(
        d.path(),
        &["test-package@1.0.1", "--dry-run"],
        vec![doc.clone()],
        true,
    );
    assert_eq!(out, "- test-package@1.0.1\n");
    assert_eq!(req[0].0, "GET /test-package?write=true");
    let mut updated = single(PKG, "1.0.0");
    updated["_rev"] = "2-new".into();
    fs::write(d.path().join(".npmrc"), "loglevel=silent\n").unwrap();
    let (out, req) = invoke(
        d.path(),
        &["test-package@1.0.1", "--force"],
        vec![doc.clone(), doc, json!({}), updated, json!({})],
        true,
    );
    assert_eq!(out, "");
    assert_eq!(req[1].0, req[0].0);
    assert_eq!(req[2].0, "PUT /test-package/-rev/1-old");
    assert_eq!(req[2].1["dist-tags"]["latest"], "1.0.0");
    assert!(req[2].1["versions"].get("1.0.1").is_none());
    assert_eq!(
        req[4].0,
        "DELETE /test-package/-/test-package-1.0.1.tgz/-rev/2-new"
    );
}
const MEMBERS: [(&str, &str, &str); 3] = [
    ("workspace-a", "workspace-a", "1.2.3-a"),
    ("workspace-b", "workspace-b", "1.2.3-b"),
    ("workspace-c", "workspace-n", "1.2.3-n"),
];
fn workspaces() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    write(
        d.path(),
        json!({"name":PKG,"version":"1.0.0","workspaces":["workspace-a","workspace-b","workspace-c"]}),
    );
    for (path, name, version) in MEMBERS {
        write(&d.path().join(path), json!({"name":name,"version":version}));
    }
    d
}
fn packuments() -> Vec<Value> {
    MEMBERS.iter().map(|(_, name, v)| single(name, v)).collect()
}
#[test]
fn workspace_preflight_and_delete() {
    let d = workspaces();
    let (out, req) = invoke(
        d.path(),
        &["--workspaces", "--dry-run", "--force"],
        packuments(),
        true,
    );
    assert_eq!(out, "- workspace-a\n- workspace-b\n- workspace-n\n");
    assert!(req.iter().all(|(method, _)| method.starts_with("GET ")));
    let mut replies = packuments();
    for doc in packuments() {
        replies.extend([doc, json!({})]);
    }
    let (actual, req) = invoke(d.path(), &["--workspaces", "--force"], replies, true);
    assert_eq!(actual, out);
    for (i, (_, name, _)) in MEMBERS.iter().enumerate() {
        assert_eq!(req[i].0, format!("GET /{name}?write=true"));
        assert_eq!(req[i * 2 + 3].0, req[i].0);
        assert_eq!(req[i * 2 + 4].0, format!("DELETE /{name}/-rev/1-old"));
    }
}
#[test]
fn workspace_constraints() {
    let d = workspaces();
    for (args, msg) in [
        (
            vec!["-w", "workspace-a", "workspace-a"],
            "Refusing to delete entire project",
        ),
        (vec!["--workspaces"], "requires --force"),
        (vec!["--workspaces", "--force", SPEC], "no package argument"),
        (
            vec!["--workspaces", "--force", "--dry-run", "--dry-run=false"],
            "conflicting dry-run",
        ),
    ] {
        let (err, _) = invoke(d.path(), &args, vec![], false);
        assert!(err.contains(msg), "{err}");
    }
    let last = d.path().join("workspace-c");
    write(&last, json!({"name":"workspace-n"}));
    assert!(
        invoke(d.path(), &["--workspaces", "--force"], vec![], false)
            .0
            .contains("exact member versions")
    );
    write(
        &last,
        json!({"name":"workspace-n","version":"1.2.3-n","publishConfig":{"registry":"http://127.0.0.1:1/"}}),
    );
    assert!(
        invoke(d.path(), &["--workspaces", "--force"], vec![], false)
            .0
            .contains("EREGISTRY")
    );
}
#[test]
fn workspace_identity_and_revision() {
    let d = workspaces();
    for (field, value, error) in [
        ("name", json!("other"), "EMANIFESTMISMATCH"),
        ("versions", json!({}), "E404"),
        ("_rev", json!("../incorrect"), "Invalid package revision"),
    ] {
        let mut docs = packuments();
        docs[2][field] = value;
        let (err, req) = invoke(d.path(), &["--workspaces", "--force"], docs, false);
        assert!(err.contains(error), "{err}");
        assert!(req.iter().all(|(method, _)| method.starts_with("GET ")));
    }
    let mut docs = packuments();
    let mut changed = docs[0].clone();
    changed["_rev"] = "2-new".into();
    docs.push(changed);
    let (err, req) = invoke(d.path(), &["--workspaces", "--force"], docs, false);
    assert!(err.contains("ECONFLICT"), "{err}");
    assert!(req.iter().all(|(method, _)| method.starts_with("GET ")));
}

// Exercise registry choice with read-only previews. The write path still
// requires explicit confirmation of a matching registry.
#[test]
fn preview_registry_selection() {
    for mode in ["manifest", "explicit", "named", "scoped"] {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = format!("http://{}/", listener.local_addr().unwrap());
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        let fallback = format!("http://{}/", other.local_addr().unwrap());
        let name = if mode == "scoped" {
            "@npm/test-package"
        } else {
            PKG
        };
        let registry = if matches!(mode, "manifest" | "named") {
            &target
        } else {
            &fallback
        };
        write(
            dir,
            json!({
                "name":PKG, "version":"1.0.0",
                "publishConfig":{"registry":registry,"other":"private-fixture-value"}
            }),
        );
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        for (key, _) in std::env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_lowercase()
                .starts_with("npm_config_")
            {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(dir)
            .env("HOME", dir)
            .env("USERPROFILE", dir)
            .env("NO_PROXY", "*")
            .env("npm_config_registry", &fallback)
            .args(["unpublish", "--force", "--dry-run", "--fetch-retries=0"]);
        match mode {
            "explicit" => {
                cmd.args(["--registry", &target]);
            }
            "named" => {
                cmd.arg(PKG);
            }
            "scoped" => {
                fs::write(dir.join(".npmrc"), format!("@npm:registry={target}\n")).unwrap();
                cmd.arg(name);
            }
            _ => {}
        }
        let replies = vec![("200 OK", single(name, "1.0.0"))];
        let server = registry::serve(listener.try_clone().unwrap(), replies);
        drop(other);
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{mode}: {out:?}");
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 1);
        let escaped = name.replace('/', "%2f");
        assert_eq!(requests[0].0, format!("GET /{escaped}?write=true"));
        listener.set_nonblocking(true).unwrap();
        assert!(listener.accept().is_err());
        let stdout = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
        assert_eq!(stdout, format!("- {name}\n"));
        let log = String::from_utf8(out.stderr).unwrap();
        assert!(log.contains("using --force Recommended protections disabled."));
        assert_eq!(
            log.contains(r#"Unknown publishConfig config "other""#),
            mode != "scoped",
            "{log}"
        );
        assert!(!log.contains("private-fixture-value"));
    }
}

// test/lib/commands/unpublish.js:459 covers CLI precedence without a package
// argument. Exercise both the read-only preview and the revision-bound
// request against the explicit loopback registry.
#[test]
fn explicit_force_overrides_generic_publish_registry() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path();
    let cli = TcpListener::bind("127.0.0.1:0").unwrap();
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let target = format!("http://{}/cli/", cli.local_addr().unwrap());
    let fallback = format!("http://{}/manifest/", other.local_addr().unwrap());
    write(
        dir,
        json!({"name":PKG,"version":"1.0.0","publishConfig":{"registry":fallback}}),
    );
    let original = fs::read(dir.join("package.json")).unwrap();
    let run = |args: &[&str]| {
        isolated_command(dir)
            .env("HOME", dir)
            .env("USERPROFILE", dir)
            .env("NO_PROXY", "*")
            .args(["unpublish", "--force", "--registry", &target])
            .args(["--fetch-retries=0", "--fetch-timeout=2000"])
            .args(args)
            .output()
            .unwrap()
    };
    for args in [vec!["--offline", "--dry-run"], vec!["--offline"]] {
        let code = "ENOTCACHED";
        let out = run(&args);
        assert!(!out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(code),
            "{out:?}"
        );
    }
    for socket in [&cli, &other] {
        socket.set_nonblocking(true).unwrap();
        assert_eq!(
            socket.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    let replies = vec![("200 OK", single(PKG, "1.0.0"))];
    let worker = registry::serve(cli.try_clone().unwrap(), replies);
    let out = run(&["--dry-run"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "- test-package\n");
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].0, "GET /cli/test-package?write=true");

    let replies = vec![
        ("200 OK", single(PKG, "1.0.0")),
        ("200 OK", single(PKG, "1.0.0")),
        ("200 OK", json!({})),
    ];
    let worker = registry::serve(cli.try_clone().unwrap(), replies);
    let out = run(&[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "- test-package\n");
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[1].0, requests[0].0);
    assert_eq!(requests[0].0, "GET /cli/test-package?write=true");
    assert_eq!(requests[2].0, "DELETE /cli/test-package/-rev/1-old");
    for socket in [&cli, &other] {
        assert_eq!(
            socket.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    assert_eq!(fs::read(dir.join("package.json")).unwrap(), original);
}

// test/lib/commands/unpublish.js:424,459,489,519. The npm CLI combines
// publishConfig with scoped npmrc keys before picking a registry. Distinct
// path prefixes expose incorrect selection without contacting another host.
#[test]
fn scoped_publish_config_and_explicit_registry_precedence() {
    const SCOPED: &str = "@npm/test-package";
    for (project_scope, manifest_scope, explicit, named, expected) in [
        (true, false, false, false, "project-scope"),
        (true, true, false, true, "manifest-scope"),
        (true, false, true, true, "project-scope"),
        (false, true, true, false, "manifest-scope"),
        (false, false, true, false, "cli"),
        (false, false, false, true, "manifest"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", server.local_addr().unwrap());
        let mut settings = json!({"registry":format!("{origin}/manifest/")});
        if manifest_scope {
            settings["@npm:registry"] = format!("{origin}/manifest-scope/").into();
        }
        write(
            dir,
            json!({"name":SCOPED,"version":"1.0.0","publishConfig":settings}),
        );
        if project_scope {
            fs::write(
                dir.join(".npmrc"),
                format!("@npm:registry={origin}/project-scope/\n"),
            )
            .unwrap();
        }
        let mut command = isolated_command(dir);
        command
            .env("HOME", dir)
            .env("USERPROFILE", dir)
            .env("NO_PROXY", "*")
            .env("npm_config_registry", format!("{origin}/default/"))
            .args(["unpublish", "--dry-run", "--force", "--fetch-retries=0"])
            .arg("--fetch-timeout=2000");
        if explicit {
            command.arg(format!("--registry={origin}/cli/"));
        }
        if named {
            command.arg(SCOPED);
        }
        let replies = vec![("200 OK", single(SCOPED, "1.0.0"))];
        let worker = registry::serve(server, replies);
        let out = command.output().unwrap();
        assert!(out.status.success(), "{expected} {out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            "- @npm/test-package\n"
        );
        let requests = worker.join().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].0,
            format!("GET /{expected}/@npm%2ftest-package?write=true")
        );
    }
}

#[test]
fn scoped_changes_require_the_preview_destination() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", server.local_addr().unwrap());
    let name = "@npm/test-package";
    write(dir, json!({"name":PKG,"version":"1.0.0"}));
    fs::write(
        dir.join(".npmrc"),
        format!("@npm:registry={origin}/selected/\n"),
    )
    .unwrap();
    let run = |registry: &str| {
        isolated_command(dir)
            .env("HOME", dir)
            .env("USERPROFILE", dir)
            .env("NO_PROXY", "*")
            .args(["unpublish", name, "--force", "--fetch-retries=0"])
            .arg("--fetch-timeout=2000")
            .arg(format!("--registry={origin}/{registry}"))
            .output()
            .unwrap()
    };
    let rejected = run("different");
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("EREGISTRY"));
    server.set_nonblocking(true).unwrap();
    assert_eq!(
        server.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );

    let replies = vec![
        ("200 OK", single(name, "1.0.0")),
        ("200 OK", single(name, "1.0.0")),
        ("200 OK", json!({})),
    ];
    let worker = registry::serve(server, replies);
    let out = run("selected");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "- @npm/test-package\n"
    );
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[1].0, requests[0].0);
    assert_eq!(
        requests[0].0,
        "GET /selected/@npm%2ftest-package?write=true"
    );
    assert_eq!(
        requests[2].0,
        "DELETE /selected/@npm%2ftest-package/-rev/1-old"
    );
}

#[test]
fn changed_registry_snapshot_prevents_unpublish() {
    let d = tempfile::tempdir().unwrap();
    let initial = single(PKG, "1.0.0");
    for mut changed in [initial.clone(), single(PKG, "1.0.1")] {
        if changed == initial {
            changed["_rev"] = "2-new".into();
        }
        let (error, requests) = invoke(
            d.path(),
            &[PKG, "--force"],
            vec![initial.clone(), changed],
            false,
        );
        assert!(error.contains("ECONFLICT"), "{error}");
        assert_eq!(requests.len(), 2);
        assert!(
            requests
                .iter()
                .all(|(line, _)| line == "GET /test-package?write=true")
        );
    }
}
