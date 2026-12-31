//! CLI version and workspaces/libnpmversion/test/version.js release cases.
#[path = "support/isolated_registry.rs"]
mod isolated_registry;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str], success: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .arg("version")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}
fn read(root: &Path, file: &str) -> Value {
    serde_json::from_slice(&fs::read(root.join(file)).unwrap()).unwrap()
}

#[test]
fn list_and_update_lockfile() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("package.json"),
        "{\r\n\t\"name\": \"fixture\",\r\n\t\"version\": \"1.2.0\",\r\n\t\"_id\": \"old\"\r\n}\r\n",
    )
    .unwrap();
    let lock = json!({"version":"1.2.0","lockfileVersion":3,"packages":{"":{"version":"1.2.0"},"node_modules/foo":{"version":"5.6.7"}}});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let listed: Value = serde_json::from_str(&run(root, &["--json"], true)).unwrap();
    assert_eq!(listed["fixture"], "1.2.0");
    assert_eq!(listed["npm"], "12.2.3");
    assert!(listed["node"].is_string());
    assert!(run(root, &[], true).contains("fixture: '1.2.0'"));
    for (request, want) in [
        ("major", "2.0.0"),
        ("minor", "2.1.0"),
        ("patch", "2.1.1"),
        ("prepatch", "2.1.2-beta.0"),
        ("prerelease", "2.1.2-beta.1"),
        ("v3.4.5", "3.4.5"),
    ] {
        assert_eq!(
            run(
                root,
                &[request, "--preid=beta", "--no-git-tag-version"],
                true
            ),
            format!("v{want}")
        );
        assert_eq!(
            read(root, "package.json"),
            json!({"name":"fixture","version":want})
        );
        let updated = read(root, "package-lock.json");
        assert_eq!(updated["packages"][""]["version"], want);
        assert_eq!(updated["version"], want);
        assert_eq!(updated["packages"]["node_modules/foo"]["version"], "5.6.7");
    }
    assert!(
        fs::read_to_string(root.join("package.json"))
            .unwrap()
            .contains("\r\n\t\"version\"")
    );
    run(root, &["3.4.5"], false);
    run(root, &["nonsense"], false);
    assert_eq!(
        run(
            root,
            &[
                "3.4.5",
                "--allow-same-version",
                "--tag-version-prefix=release-"
            ],
            true
        ),
        "release-3.4.5"
    );
}

#[test]
fn preversion_failure_and_ignore_scripts() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"foo","scripts":{"preversion":"exit 3"}}"#,
    )
    .unwrap();
    run(root, &["minor"], false);
    assert!(read(root, "package.json").get("version").is_none());
    assert_eq!(run(root, &["minor", "--ignore-scripts"], true), "v0.1.0");
}

#[test]
#[cfg(unix)]
fn lifecycle_order() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let script =
        "echo $npm_lifecycle_event $npm_package_version $npm_old_version $npm_new_version >> trace";
    let pkg = json!({"name":"fixture","version":"1.0.0","scripts":{"preversion":script,"version":script,"postversion":script}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    run(root, &["patch"], true);
    assert_eq!(
        fs::read_to_string(root.join("trace")).unwrap(),
        "preversion 1.0.0 1.0.0 1.0.1\nversion 1.0.1 1.0.0 1.0.1\npostversion 1.0.1 1.0.0 1.0.1\n"
    );
}

#[test]
fn only_tag_when_explicit_and_clean() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Fixture"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    git(&["config", "commit.gpgSign", "false"]);
    git(&["config", "tag.gpgSign", "false"]);
    fs::write(
        root.join("package.json"),
        r#"{"name":"foo","version":"1.0.0"}"#,
    )
    .unwrap();
    git(&["add", "package.json"]);
    git(&["commit", "-qm", "fixture"]);
    run(root, &["patch"], true);
    assert_eq!(git(&["tag"]), "");
    run(root, &["patch", "--git-tag-version"], false);
    assert_eq!(read(root, "package.json")["version"], "1.0.1");
    git(&["commit", "-qam", "before tag"]);
    run(
        root,
        &["minor", "--git-tag-version", "--message", "release %s"],
        true,
    );
    assert_eq!(git(&["tag"]), "v1.1.0");
    assert_eq!(git(&["log", "-1", "--format=%s"]), "release 1.1.0");
    run(root, &["patch", "--no-git-tag-version"], true);
    assert_eq!(run(root, &["from-git"], true), "v1.1.0");
    assert_eq!(git(&["status", "--porcelain"]), "");
    let first = git(&["rev-parse", "v1.1.0^{}"]);
    run(
        root,
        &[
            "1.1.0",
            "--allow-same-version",
            "--git-tag-version",
            "-m",
            "same %s %s",
        ],
        true,
    );
    assert_ne!(git(&["rev-parse", "v1.1.0^{}"]), first);
    assert_eq!(git(&["log", "-1", "--format=%s"]), "same 1.1.0 1.1.0");
    fs::write(root.join("unrelated"), "work in progress").unwrap();
    git(&["add", "unrelated"]);
    run(
        root,
        &[
            "patch",
            "--git-tag-version",
            "--force",
            "--tag-version-prefix=rel-",
        ],
        true,
    );
    assert_eq!(git(&["status", "--porcelain"]), "A  unrelated");
    assert_eq!(git(&["cat-file", "-t", "rel-1.1.1"]), "tag");
    // npm/cli 7acc3775 version.js passes message="%s" to libnpmversion
    // commit.js and tag.js. Only the tag name takes tag-version-prefix.
    assert_eq!(git(&["log", "-1", "--format=%s"]), "1.1.1");
    let subject = git(&["tag", "--list", "rel-1.1.1", "--format=%(subject)"]);
    assert_eq!(subject, "1.1.1");

    // npm/cli config definitions for message (-m), tag-version-prefix and
    // preid are resolved even before the version subcommand.
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["-m=\u{feff}next %s\u{feff}", "--preid", "beta"])
        .args(["--tag-version-prefix", "r-"])
        .args(["version", "preminor", "--git-tag-version", "--force"])
        .arg("--loglevel=warn")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(git(&["log", "-1", "--format=%s"]), "next 1.2.0-beta.0");
    assert_eq!(git(&["cat-file", "-t", "r-1.2.0-beta.0"]), "tag");
    assert_eq!(git(&["status", "--porcelain"]), "A  unrelated");

    // npm/cli 7acc3775 workspaces/libnpmversion/lib/enforce-clean.js
    // logs through proc-log. Suppressing its warning must not skip Git.
    let message = "Git working directory not clean, proceeding forcefully.";
    assert!(String::from_utf8_lossy(&out.stderr).contains(message));
    for (level, tag) in [("silent", "v1.2.0"), ("error", "v1.2.1")] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["version", "patch", "--git-tag-version", "--force"])
            .args(["--ignore-scripts", "--loglevel", level])
            .output()
            .unwrap();
        assert!(out.status.success(), "{level}: {out:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains(message));
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), tag);
        assert_eq!(git(&["cat-file", "-t", tag]), "tag");
        assert_eq!(git(&["status", "--porcelain"]), "A  unrelated");
    }
}

#[test]
fn workspace_version_and_explicit_save() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        json!({"name":"root","version":"1.0.0","workspaces":["packages/*"]}).to_string(),
    )
    .unwrap();
    for name in ["a", "b"] {
        let path = root.join("packages").join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("package.json"),
            json!({"name":name,"version":"2.0.0"}).to_string(),
        )
        .unwrap();
    }
    let lock = json!({"name":"root","version":"1.0.0","lockfileVersion":3,"packages":{"":{"version":"1.0.0"},"packages/a":{"version":"2.0.0"},"packages/b":{"version":"2.0.0"}}});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let list: Value = serde_json::from_str(&run(root, &["--workspaces", "--json"], true)).unwrap();
    assert_eq!(list["root"], "1.0.0");
    assert_eq!(list["a"], "2.0.0");
    assert_eq!(list["b"], "2.0.0");
    assert_eq!(
        run(root, &["patch", "-w", "b"], true).replace("\r\n", "\n"),
        "b\nv2.0.1"
    );
    assert_eq!(read(root, "package-lock.json"), lock);
    assert_eq!(
        run(root, &["minor", "-w", "a", "--save"], true).replace("\r\n", "\n"),
        "a\nv2.1.0"
    );
    let after = read(root, "package-lock.json");
    assert_eq!(after["packages"]["packages/a"]["version"], "2.1.0");
    assert_eq!(after["packages"]["packages/b"]["version"], "2.0.0");
    assert_eq!(read(root, "package.json")["version"], "1.0.0");
    assert_eq!(read(root, "packages/b/package.json")["version"], "2.0.1");
}

#[test]
fn version_config_and_lifecycle_failures() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join(".npmrc"),
        "ignore-scripts=true\npreid=beta\ntag-version-prefix=release-\n",
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        json!({"name":"local","version":"1.2.3","scripts":{"version":"exit 1"}}).to_string(),
    )
    .unwrap();
    assert_eq!(run(root, &["preminor"], true), "release-1.3.0-beta.0");
    run(root, &["minor", "--no-ignore-scripts"], false);
    assert_eq!(read(root, "package.json")["version"], "1.3.0");
}

#[test]
fn workspace_preflight_before_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"project","workspaces":["packages/a"]}"#,
    )
    .unwrap();
    fs::create_dir_all(root.join("packages/a")).unwrap();
    let file = root.join("packages/a/package.json");
    let before = r#"{"name":"a","version":"1.0.0"}"#;
    fs::write(&file, before).unwrap();
    let invoke = |update: bool| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_strict_allow_scripts", "true")
            .env("npm_config_allow_scripts", "native")
            .args([
                "version",
                "patch",
                "--workspaces",
                if update {
                    "--workspaces-update"
                } else {
                    "--no-workspaces-update"
                },
            ])
            .output()
            .unwrap()
    };
    let err = invoke(true);
    assert!(!err.status.success());
    assert!(
        String::from_utf8_lossy(&err.stderr).contains("EALLOWSCRIPTS"),
        "{err:?}"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    let success = invoke(false);
    assert!(success.status.success(), "{success:?}");
    assert_eq!(read(root, "packages/a/package.json")["version"], "1.0.1");
}

#[test]
fn workspace_reports_and_updates() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"project","version":"1.0.0","workspaces":["workspace-*"]}"#,
    )
    .unwrap();
    for name in ["workspace-a", "workspace-b", "workspace-c"] {
        let path = root.join(name);
        fs::create_dir_all(&path).unwrap();
        let mut pkg = json!({"name":name,"version":"1.0.0"});
        if name == "workspace-b" {
            pkg.as_object_mut().unwrap().remove("version");
        }
        if name == "workspace-c" {
            pkg.as_object_mut().unwrap().remove("name");
        }
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    }
    let listed: Value =
        serde_json::from_str(&run(root, &["--workspaces", "--json"], true)).unwrap();
    assert_eq!(listed["workspace-a"], "1.0.0");
    assert_eq!(listed["project"], "1.0.0");
    for name in ["workspace-b", "workspace-c"] {
        assert!(listed.get(name).is_none());
        fs::write(
            root.join(name).join("package.json"),
            json!({"name":name,"version":"1.0.0"}).to_string(),
        )
        .unwrap();
    }
    let single: Value =
        serde_json::from_str(&run(root, &["--json", "-w", "workspace-b"], true)).unwrap();
    assert_eq!(single["workspace-b"], "1.0.0");
    assert_eq!(single["project"], "1.0.0");
    assert!(single.get("workspace-a").is_none());
    run(root, &["--workspaces", "foo", "bar"], false);
    let lock = json!({"name":"project","version":"1.0.0","lockfileVersion":3,"packages":{
        "":{"name":"project","version":"1.0.0"},"workspace-a":{"version":"1.0.0"},"workspace-b":{"version":"1.0.0"},"workspace-c":{"version":"1.0.0"}}});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let out = run(root, &["--workspaces", "major", "--save"], true);
    assert_eq!(
        out.replace("\r\n", "\n"),
        "workspace-a\nv2.0.0\nworkspace-b\nv2.0.0\nworkspace-c\nv2.0.0"
    );
    let after = read(root, "package-lock.json");
    for name in ["workspace-a", "workspace-b", "workspace-c"] {
        assert_eq!(after["packages"][name]["version"], "2.0.0");
    }
    run(
        root,
        &["--workspaces", "minor", "--no-workspaces-update", "--save"],
        true,
    );
    assert_eq!(read(root, "package-lock.json"), after);
    assert_eq!(read(root, "workspace-a/package.json")["version"], "2.1.0");
}
#[test]
fn missing_manifest_still_reports_runtime() {
    let tmp = tempfile::tempdir().unwrap();
    let report: Value = serde_json::from_str(&run(tmp.path(), &["--json"], true)).unwrap();
    assert_eq!(report["npm"], "12.2.3");
    assert!(report["node"].is_string());
    assert!(report.get("undefined").is_none());
}

#[test]
fn strict_review_is_scoped_and_precedes_workspace_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut project = json!({"name":"project","workspaces":["packages/*"]});
    let owner = json!({"name":"owner","version":"1.0.0","dependencies":{"native":"1.0.0"}});
    let other = json!({"name":"other","version":"1.0.0"});
    for pkg in [&owner, &other] {
        let dir = root.join("packages").join(pkg["name"].as_str().unwrap());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    let lock = json!({
        "lockfileVersion":3,
        "packages":{
            "":project,
            "packages/owner":owner,
            "packages/other":other,
            "node_modules/owner":{"link":true,"resolved":"packages/owner"},
            "node_modules/other":{"link":true,"resolved":"packages/other"},
            "node_modules/native":{
                "name":"native","version":"1.0.0","hasInstallScript":true,
                "resolved":"https://registry.npmjs.org/native/-/native-1.0.0.tgz",
                "scripts":{"install":"echo unexpected > ran"}
            }
        }
    });
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let bump = |member: &str| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env_clear()
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true")
            .args(["version", "patch", "-w", member, "--strict-allow-scripts"])
            .arg("--save")
            .output()
            .unwrap()
    };
    let blocked = bump("owner");
    assert_eq!(blocked.status.code(), Some(1), "{blocked:?}");
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("ESTRICTALLOWSCRIPTS"));
    assert_eq!(read(root, "packages/owner/package.json"), owner);
    assert_eq!(read(root, "package-lock.json"), lock);
    let ok = bump("other");
    assert!(ok.status.success(), "{ok:?}");
    project["allowScripts"] = json!({"native":false});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    let denied = bump("owner");
    assert!(denied.status.success(), "{denied:?}");
    let saved = read(root, "package-lock.json");
    for name in ["packages/owner", "packages/other"] {
        assert_eq!(saved["packages"][name]["version"], "1.0.1");
    }
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("ran").exists());
}

// npm/cli 7acc3775 lib/npm.js execCommandClass and lib/commands/version.js:
// the owner check precedes both the report and the first release hook.
#[test]
fn version_checks_developer_engines_before_running_release_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let owner = json!({
        "name":"app","version":"1.0.0",
        "scripts":{"preversion":"echo ran > marker"},
        "devEngines":{"cpu":{"name":"impossible"}}
    });
    let manifest = root.join("package.json");
    fs::write(&manifest, owner.to_string()).unwrap();
    let bump = ["version", "patch", "--no-git-tag-version"];
    for args in [&["version"][..], &bump] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("mod error code EBADDEVENGINES"), "{err}");
        assert!(!root.join("marker").exists());
        assert_eq!(fs::read_to_string(&manifest).unwrap(), owner.to_string());
    }
    let flags = [
        "patch",
        "--force",
        "--ignore-scripts",
        "--no-git-tag-version",
    ];
    assert_eq!(run(root, &flags, true), "v1.0.1");
    assert_eq!(read(root, "package.json")["version"], "1.0.1");
    assert!(!root.join("marker").exists());
}

// npm/cli 7acc3775 lib/commands/version.js list and listWorkspaces.
// Extend "workspace with missing name or version" to falsey fields and
// retain the original JSON type of a truthy non-string version.
#[test]
fn version_report_skips_empty_fields_and_preserves_json_types() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = root.join("package.json");
    for (name, version) in [
        ("", json!("1.0.0")),
        ("blank", json!("")),
        ("zero", json!(0)),
        ("__proto__", json!("1.0.0")),
        ("numeric", json!(2)),
    ] {
        let body = json!({"name":name,"version":version}).to_string();
        fs::write(&path, &body).unwrap();
        let report: Value = serde_json::from_str(&run(root, &["--json"], true)).unwrap();
        if name == "numeric" {
            assert_eq!(report[name], 2);
        } else {
            assert!(report.get(name).is_none(), "{report}");
        }
        assert!(report["npm"].is_string());
        assert_eq!(fs::read_to_string(&path).unwrap(), body);
    }
}

// npm/cli 7acc3775 Version.list and display.js getJsonBuffer apply
// JavaScript property conversion and Number semantics to the report.
#[test]
fn version_report_coerces_truthy_names_and_buffers_numeric_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = root.join("package.json");
    for (name, key) in [
        (json!(42), "42"),
        (json!(true), "true"),
        (json!(["a", "b"]), "a,b"),
        (json!({}), "[object Object]"),
        (json!([]), ""),
    ] {
        let pkg = json!({"name":name,"version":9_007_199_254_740_993_u64});
        fs::write(&path, pkg.to_string()).unwrap();
        let report: Value = serde_json::from_str(&run(root, &["--json"], true)).unwrap();
        assert_eq!(report[key], 9_007_199_254_740_992_u64);
        assert!(report["npm"].is_string());
    }
    fs::write(&path, r#"{"name":"0","version":"1.0.0"}"#).unwrap();
    let report: Value = serde_json::from_str(&run(root, &["--json"], true)).unwrap();
    assert_eq!(report, json!(["1.0.0"]));
}

// npm/cli 7acc3775 test/lib/commands/version.js "failure reading package.json".
// JSON.parse in Version.list rejects a UTF-8 BOM even though the regular
// manifest loader accepts it for other commands.
#[test]
fn version_report_ignores_a_root_manifest_with_a_bom() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("package.json");
    let body = "\u{feff}{\"name\":\"bom\",\"version\":\"3.0.0\"}";
    fs::write(&path, body).unwrap();
    let report: Value = serde_json::from_str(&run(tmp.path(), &["--json"], true)).unwrap();
    assert!(report.get("bom").is_none());
    assert!(report["npm"].is_string());
    assert_eq!(fs::read_to_string(path).unwrap(), body);
}

// npm/cli 7acc3775 Version.listWorkspaces parses each selected file
// before list optionally loads the project. A BOM fails only that first pass.
#[test]
fn version_report_rejects_a_bom_in_selected_workspaces() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("member");
    fs::create_dir(&member).unwrap();
    let owner = r#"{"name":"owner","version":"1.0.0","workspaces":["member"]}"#;
    let child = r#"{"name":"child","version":"2.0.0"}"#;
    let owner_file = root.join("package.json");
    let member_file = member.join("package.json");
    let failure = |args: &[&str]| {
        let output = run(root, args, false);
        let report: Value = serde_json::from_str(&output).unwrap();
        let summary = report["error"]["summary"].as_str().unwrap();
        assert!(summary.contains("Unexpected token"), "{summary}");
        assert!(summary.contains("is not valid JSON"), "{summary}");
    };
    fs::write(&owner_file, owner).unwrap();
    fs::write(&member_file, format!("\u{feff}{child}")).unwrap();
    failure(&["--workspaces", "--json"]);
    fs::write(&member_file, child).unwrap();
    fs::write(&owner_file, format!("\u{feff}{owner}")).unwrap();
    let args = ["--workspaces", "--json", "--no-include-workspace-root"];
    let report: Value = serde_json::from_str(&run(root, &args, true)).unwrap();
    assert_eq!(report["child"], "2.0.0");
    assert!(report.get("owner").is_none());
    failure(&["--workspaces", "--json", "--include-workspace-root"]);
}

// npm/cli 7acc3775 test/lib/commands/version.js "with one arg, all
// workspaces, saves package.json" and Arborist reify.js usePackageLock.
#[test]
fn workspace_save_respects_the_package_lock_switch_and_config() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("member");
    fs::create_dir(&member).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","version":"1.0.0","workspaces":["member"]}"#,
    )
    .unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"member","version":"1.0.0"}"#,
    )
    .unwrap();
    let lock = r#"{"lockfileVersion":3,"packages":{"member":{"version":"1.0.0"}}}"#;
    fs::write(root.join("package-lock.json"), lock).unwrap();
    let flags = ["patch", "--workspaces", "--save", "--no-package-lock"];
    run(root, &flags, true);
    assert_eq!(read(&member, "package.json")["version"], "1.0.1");
    fs::write(root.join(".npmrc"), "package-lock=false\n").unwrap();
    run(root, &flags[..3], true);
    assert_eq!(read(&member, "package.json")["version"], "1.0.2");
    let bytes = fs::read_to_string(root.join("package-lock.json")).unwrap();
    assert_eq!(bytes, lock);
    let flags = ["patch", "--workspaces", "--save", "--package-lock"];
    run(root, &flags, true);
    let after = read(root, "package-lock.json");
    assert_eq!(after["packages"]["member"]["version"], "1.0.3");
}

// npm/cli 7acc3775 update-workspaces.js -> Arborist reify.js and
// shrinkwrap.js save({ format }). Only the public lock uses this choice.
#[test]
fn workspace_save_preserves_lock_metadata_and_respects_formatting() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("member");
    fs::create_dir(&member).unwrap();
    fs::write(
        root.join("package.json"),
        "{\n\t\"name\": \"root\",\n\t\"workspaces\": [\"member\"]\n}\n",
    )
    .unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"member","version":"1.0.0"}"#,
    )
    .unwrap();
    let path = root.join("package-lock.json");
    let lock = json!({
        "lockfileVersion":3, "custom":true,
        "packages":{"member":{"version":"1.0.0","license":"MIT"}}
    });
    fs::write(&path, format!("{lock:#}\n")).unwrap();
    for (flag, version, compact) in [
        ("--no-format-package-lock", "1.0.1", true),
        ("--format-package-lock", "1.0.2", false),
    ] {
        run(root, &["patch", "--workspaces", "--save", flag], true);
        let body = fs::read_to_string(&path).unwrap();
        if compact {
            assert!(!body.contains('\n'), "{body}");
        } else {
            assert!(body.starts_with("{\n\t\"lockfileVersion\":"), "{body}");
            assert!(body.ends_with('\n'));
        }
        let after: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(after["packages"]["member"]["version"], version);
        assert_eq!(after["packages"]["member"]["license"], "MIT");
        assert_eq!(after["custom"], true);
    }
}

// npm/cli 7acc3775 lib/utils/update-workspaces.js delegates to Arborist.
// A lock-only update records all workspace links but installs none of them.
#[test]
fn version_lock_only_creates_a_workspace_graph_without_installing_links() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","version":"1.0.0","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    for name in ["a", "b"] {
        let path = root.join("packages").join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("package.json"),
            json!({"name":name,"version":"1.0.0"}).to_string(),
        )
        .unwrap();
    }
    let args = ["patch", "-w", "a", "--save", "--package-lock-only"];
    run(root, &args, true);
    let lock = read(root, "package-lock.json");
    assert_eq!(lock["lockfileVersion"], 3);
    let packages = &lock["packages"];
    assert_eq!(packages[""]["workspaces"], json!(["packages/*"]));
    assert_eq!(packages["packages/a"]["version"], "1.0.1");
    assert_eq!(packages["packages/b"]["version"], "1.0.0");
    for name in ["a", "b"] {
        let entry = &packages[format!("node_modules/{name}")];
        assert_eq!(entry["resolved"], format!("packages/{name}"));
        assert_eq!(entry["link"], true);
    }
    assert!(!root.join("node_modules").exists());
}

// npm/cli 7acc3775 version.js change uses output.standard independently
// of the log level used by npm.js for the force warning.
#[test]
fn version_log_level_controls_warnings_but_preserves_release_output() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let body = r#"{"name":"app","version":"1.0.0","scripts":{"preversion":"echo ran > marker"}}"#;
    for (flags, warn) in [
        (&["--loglevel=error"][..], false),
        (&["--quiet"], true),
        (&["--quiet", "--loglevel", "silent"], false),
        (&["--loglevel=error", "--quiet"], true),
    ] {
        fs::write(root.join("package.json"), body).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["version", "--offline", "patch", "--force"])
            .args(["--ignore-scripts", "--no-git-tag-version"])
            .args(flags)
            .output()
            .unwrap();
        assert!(out.status.success(), "{flags:?} {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        let message = "Recommended protections disabled.";
        assert_eq!(err.contains(message), warn, "{err}");
        assert_eq!(out.stdout, b"v1.0.1\n");
        assert!(!root.join("marker").exists());
    }
}

// npm/cli 7acc3775 update-workspaces.js and Arborist reify.js. A fresh
// lock-only graph resolves registry metadata, including transitive requests.
#[test]
fn version_workspace_lock_only_resolves_registry_metadata_and_reuses_it_offline() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let graph = json!({"registry":[
        {"name":"leaf","version":"1.0.0"},
        {"name":"dep","version":"1.0.0","dependencies":{"leaf":"1"}}
    ]});
    let server = isolated_registry::Registry::start(&graph, false);
    let registry = server.url.clone();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","version":"1.0.0","workspaces":["member"]}"#,
    )
    .unwrap();
    let member = root.join("member");
    fs::create_dir(&member).unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"member","version":"1.0.0","dependencies":{"dep":"1"}}"#,
    )
    .unwrap();
    let modules = root.join("node_modules");
    let update = |offline: bool, expected: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("NO_PROXY", "*")
            .env("npm_config_registry", "https://registry.invalid/")
            .args(["version", "patch", "--workspaces", "--save"])
            .args(["--package-lock-only", "--ignore-scripts"])
            .args(["--registry", &registry, "--fetch-retries=0", "--cache"])
            .arg(root.join("cache"))
            .arg("--lockfile-version=2")
            .arg(format!("--omit-lockfile-registry-resolved={offline}"))
            .arg(format!("--offline={offline}"))
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let lock = read(root, "package-lock.json");
        let packages = &lock["packages"];
        assert_eq!(packages["member"]["version"], expected);
        assert_eq!(packages["node_modules/dep"]["version"], "1.0.0");
        assert_eq!(packages["node_modules/leaf"]["version"], "1.0.0");
        for name in ["dep", "leaf"] {
            let entry = &packages[format!("node_modules/{name}")];
            assert_eq!(entry["resolved"].is_string(), !offline, "{entry}");
            assert!(entry["integrity"].is_string(), "{entry}");
        }
        for name in ["dep", "leaf"] {
            let legacy = &lock["dependencies"][name];
            assert_eq!(legacy["resolved"].is_string(), !offline, "{legacy}");
            assert!(legacy["integrity"].is_string(), "{legacy}");
        }
        if offline {
            let hidden = read(root, "node_modules/.package-lock.json");
            assert_eq!(
                hidden["packages"]["node_modules/member"]["resolved"],
                "member"
            );
            for name in ["dep", "leaf"] {
                let entry = &hidden["packages"][format!("node_modules/{name}")];
                assert!(entry.get("resolved").is_none(), "{entry}");
                assert!(entry["integrity"].is_string(), "{entry}");
                assert!(!modules.join(name).exists());
            }
        } else {
            assert!(!modules.exists());
        }
    };
    update(false, "1.0.1");
    drop(server);
    fs::create_dir(&modules).unwrap();
    update(true, "1.0.2");
    fs::remove_file(root.join("package-lock.json")).unwrap();
    update(true, "1.0.3");
}

// npm/cli 7acc3775 Arborist shrinkwrap.js commit and legacyFromNode,
// invoked by version.js through update-workspaces.js.
#[test]
fn workspace_version_lock_format_retains_the_link_and_custom_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("member");
    fs::create_dir(&member).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","version":"1.0.0","workspaces":["member"]}"#,
    )
    .unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"member","version":"1.0.0"}"#,
    )
    .unwrap();
    let modules = root.join("node_modules");
    fs::create_dir(&modules).unwrap();
    let hidden = modules.join(".package-lock.json");
    for (format, version) in [(2, "1.0.1"), (3, "1.0.2"), (2, "1.0.3")] {
        let flag = format!("--lockfile-version={format}");
        let flags = [
            "patch",
            "--workspaces",
            "--save",
            "--package-lock-only",
            &flag,
        ];
        run(root, &flags, true);
        let mut lock = read(root, "package-lock.json");
        let snapshot: Value = serde_json::from_slice(&fs::read(&hidden).unwrap()).unwrap();
        assert_eq!(snapshot["lockfileVersion"], 3);
        assert_eq!(snapshot["packages"]["member"]["version"], version);
        assert_eq!(snapshot["packages"]["node_modules/member"]["link"], true);
        assert!(snapshot["packages"].get("").is_none());
        assert!(!modules.join("member").exists());
        assert_eq!(lock["lockfileVersion"], format);
        assert_eq!(lock["packages"]["member"]["version"], version);
        assert_eq!(lock["packages"]["node_modules/member"]["link"], true);
        if format == 2 {
            assert_eq!(lock["dependencies"]["member"]["version"], "file:member");
        } else {
            assert!(lock.get("dependencies").is_none());
        }
        if version == "1.0.1" {
            lock["packages"]["member"]["custom"] = json!("keep");
            fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        } else {
            assert_eq!(lock["packages"]["member"]["custom"], "keep");
        }
    }
}

// npm/cli 7acc3775 update-workspaces.js passes installStrategy to
// reify.js #saveLinkedHiddenLockfile. An undeclared workspace keeps its
// public link, but the isolated layout does not link it at the root.
#[test]
fn workspace_release_uses_the_requested_layout_only_for_hidden_links() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let modules = root.join("node_modules");
    fs::create_dir(&modules).unwrap();
    fs::create_dir(root.join("member")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","version":"1.0.0","workspaces":["member"]}"#,
    )
    .unwrap();
    fs::write(
        root.join("member/package.json"),
        r#"{"name":"member","version":"1.0.0"}"#,
    )
    .unwrap();
    for (strategy, version) in [
        ("linked", "1.0.1"),
        ("hoisted", "1.0.2"),
        ("linked", "1.0.3"),
    ] {
        let flags = [
            "patch",
            "--workspaces",
            "--save",
            "--package-lock-only",
            "--install-strategy",
            strategy,
            "--offline",
        ];
        run(root, &flags, true);
        let public = read(root, "package-lock.json");
        let hidden = read(root, "node_modules/.package-lock.json");
        assert_eq!(public["packages"]["node_modules/member"]["link"], true);
        assert_eq!(hidden["packages"]["member"]["version"], version);
        let linked = strategy == "linked";
        assert_eq!(hidden["packages"]["node_modules/member"].is_null(), linked);
        assert_eq!(hidden.get("name").is_none(), linked);
        assert!(!modules.join("member").exists());
        assert!(!modules.join(".store").exists());
    }
}

// npm/cli 7acc3775 update-workspaces.js passes update: workspaces to
// reify.js _saveIdealTree, where hasUpdates overrides save=false.
#[test]
fn version_lock_only_updates_without_saving_manifest_ranges() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let owner = json!({
        "name":"root","version":"1.0.0","workspaces":["member"],
        "devDependencies":{"member":"*"}
    });
    let modules = root.join("node_modules");
    fs::create_dir(&modules).unwrap();
    fs::create_dir(root.join("member")).unwrap();
    fs::write(root.join("package.json"), owner.to_string()).unwrap();
    fs::write(
        root.join("member/package.json"),
        r#"{"name":"member","version":"1.0.0"}"#,
    )
    .unwrap();
    let release = |flags: &[&str], expected: &str, visible: bool| {
        let mut args = vec![
            "patch",
            "--offline",
            "--workspaces",
            "--package-lock-only",
            "--install-strategy=linked",
            "--omit=dev",
        ];
        args.extend_from_slice(flags);
        run(root, &args, true);
        let public = read(root, "package-lock.json");
        let hidden = read(root, "node_modules/.package-lock.json");
        assert_eq!(public["packages"]["member"]["version"], expected);
        assert_eq!(hidden["packages"]["member"]["version"], expected);
        assert_eq!(public["packages"]["node_modules/member"]["link"], true);
        let link = &hidden["packages"]["node_modules/member"];
        assert_eq!(link.is_object(), visible);
        assert_eq!(read(root, "package.json"), owner);
        assert!(!modules.join("member").exists());
    };
    release(&["--no-save"], "1.0.1", false);
    release(&["--include", "dev"], "1.0.2", true);
    release(&["--no-package-lock"], "1.0.3", false);
    release(&["--no-workspaces-update"], "1.0.3", false);
    assert_eq!(read(root, "member/package.json")["version"], "1.0.4");
}

// npm/cli 7acc3775 test/lib/commands/version.js "with one arg, all
// workspaces, saves package.json" with the physical step disabled.
#[test]
fn version_saves_declared_workspace_ranges_and_restores_on_lock_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let owner = json!({
        "name":"root","version":"1.0.0","workspaces":["a","b"],
        "dependencies":{"a":"^1.0.0","b":"^1.0.0"},"custom":true
    });
    let manifest = root.join("package.json");
    fs::write(&manifest, owner.to_string()).unwrap();
    for name in ["a", "b"] {
        fs::create_dir(root.join(name)).unwrap();
        fs::write(
            root.join(name).join("package.json"),
            json!({"name":name,"version":"1.0.0"}).to_string(),
        )
        .unwrap();
    }
    let release = |flags: &[&str], success| {
        let mut args = vec!["major", "--save", "--package-lock-only", "--offline"];
        args.extend_from_slice(flags);
        run(root, &args, success);
    };
    release(&["--workspaces"], true);
    let saved = read(root, "package.json");
    assert_eq!(saved["dependencies"], json!({"a":"^2.0.0","b":"^2.0.0"}));
    release(&["-w", "a", "--save-prefix=~"], true);
    release(&["-w", "b", "--save-exact"], true);
    let lock = read(root, "package-lock.json");
    let saved = read(root, "package.json");
    assert_eq!(saved["dependencies"], json!({"a":"~3.0.0","b":"3.0.0"}));
    assert_eq!(lock["packages"][""]["dependencies"], saved["dependencies"]);
    assert_eq!(saved["custom"], true);
    assert!(!root.join("node_modules").exists());

    let original = fs::read(&manifest).unwrap();
    let path = root.join("package-lock.json");
    fs::write(&path, "invalid").unwrap();
    release(&["-w", "a"], false);
    assert_eq!(fs::read(&manifest).unwrap(), original);
    assert_eq!(fs::read_to_string(&path).unwrap(), "invalid");
}

// npm/cli 7acc3775 reify.js _saveIdealTree: updates persist a lock even
// when update-workspaces.js disables saving package.json by default.
#[test]
fn version_refreshes_linked_workspace_records_even_without_save() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let owner = json!({"name":"root","version":"1.0.0","workspaces":["a","b"]});
    fs::write(root.join("package.json"), owner.to_string()).unwrap();
    let mut lock = json!({
        "name":"root","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{"":owner}
    });
    for name in ["a", "b"] {
        fs::create_dir(root.join(name)).unwrap();
        fs::write(
            root.join(name).join("package.json"),
            json!({"name":name,"version":"1.0.0"}).to_string(),
        )
        .unwrap();
        lock["packages"][name] = json!({"version":"1.0.0"});
        lock["packages"][format!("node_modules/{name}")] = json!({"link":true,"resolved":name});
    }
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    run(root, &["patch", "-w", "a", "--no-save"], true);
    lock["packages"]["a"]["version"] = "1.0.1".into();
    assert_eq!(read(root, "package-lock.json"), lock);
    run(root, &["patch", "-w", "b"], true);
    lock["packages"]["b"]["version"] = "1.0.1".into();
    assert_eq!(read(root, "package-lock.json"), lock);
    run(root, &["patch", "-w", "a", "--no-workspaces-update"], true);
    assert_eq!(read(root, "package-lock.json"), lock);
    assert_eq!(read(root, "a/package.json")["version"], "1.0.2");
    assert_eq!(read(root, "package.json"), owner);
}

// npm/cli 7acc3775 update-workspaces.js calls reifyFinish. The member
// names and releases precede the optional reify report even in JSON mode.
#[test]
fn lock_only_release_reports_funding_and_honors_silent() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("member")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","version":"1.0.0","workspaces":["member"]}"#,
    )
    .unwrap();
    fs::write(
        root.join("member/package.json"),
        r#"{"name":"member","version":"1.0.0","funding":"https://example.invalid/m"}"#,
    )
    .unwrap();
    let release = |flags: &[&str]| {
        let mut args = vec!["patch", "--workspaces", "--package-lock-only", "--offline"];
        args.extend_from_slice(flags);
        run(root, &args, true).replace("\r\n", "\n")
    };
    let out = release(&["--json", "--fund"]);
    let data = out.strip_prefix("member\nv1.0.1\n").unwrap();
    let summary: Value = serde_json::from_str(data).unwrap();
    assert_eq!(summary["funding"], 1);
    assert_eq!(summary["added"], 0);
    assert_eq!(summary["remove"], json!([]));
    let text = release(&["--no-fund"]);
    assert!(
        text.starts_with("member\nv1.0.2\n\nup to date in "),
        "{text}"
    );
    assert!(!text.contains("funding"));
    assert_eq!(release(&["--silent", "--json"]), "member\nv1.0.3");
    assert!(!root.join("node_modules").exists());
}

// npm/cli 7acc3775 version.js runs libnpmversion before the Arborist
// build-ideal-tree.js engine check. Only the member has changed on failure.
#[test]
fn lock_only_release_validates_engines_before_publishing_locks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("member")).unwrap();
    for target in ["root", "member"] {
        for name in ["root", "member"] {
            let mut pkg = json!({"name":name,"version":"1.0.0"});
            let dir = if name == "root" {
                pkg["workspaces"] = json!(["member"]);
                root.to_owned()
            } else {
                root.join("member")
            };
            if name == target {
                pkg["engines"] = json!({"npm":"<1"});
            }
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        }
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["version", "patch", "--workspaces", "--package-lock-only"])
            .args(["--offline", "--engine-strict", "--no-audit", "--no-fund"])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{target}: {out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("EBADENGINE"));
        assert_eq!(read(root, "member/package.json")["version"], "1.0.1");
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
    }
}

// npm/cli test/lib/commands/version.js "too many args" under both exec
// and execWorkspaces. Reject before a valid first operand can run hooks.
#[test]
fn excess_version_arguments_print_command_usage_before_mutating_packages() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let child = root.join("child");
    fs::create_dir(&child).unwrap();
    let pkg = json!({
        "name": "root",
        "version": "1.0.0",
        "workspaces": ["child"],
        "scripts": { "preversion": "echo changed > marker" }
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let mut member = pkg.clone();
    member["name"] = "child".into();
    member.as_object_mut().unwrap().remove("workspaces");
    fs::write(child.join("package.json"), member.to_string()).unwrap();
    for args in [
        &["patch", "minor"][..],
        &["--workspace=child", "--", "patch", "minor"],
        // A literal --json is a second release operand. Removing it
        // before dispatch would authorize the first operand to mutate.
        &["patch", "--", "--json"],
        &["--workspace=child", "--", "patch", "--json"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .arg("version")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(error.contains("EUSAGE"), "{error}");
        assert!(error.contains("mod version"), "{error}");
        assert!(error.contains("--allow-same-version"), "{error}");
        assert_eq!(read(root, "package.json"), pkg);
        assert_eq!(read(&child, "package.json"), member);
        assert!(!root.join("marker").exists());
        assert!(!child.join("marker").exists());
    }
}

// npm/cli workspaces/libnpmversion/lib/version.js and
// workspaces/libnpmversion/test/version.js "explicit version": per-event
// version variables coexist with the invoking command's environment.
#[test]
fn release_hooks_receive_the_owner_prefix_and_workspace_user_agent() {
    for selected in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let target = if selected {
            let owner = json!({"name":"root","workspaces":["child"]});
            fs::write(root.join("package.json"), owner.to_string()).unwrap();
            fs::create_dir(root.join("child")).unwrap();
            root.join("child")
        } else {
            root.to_owned()
        };
        let pkg = json!({
            "name": "demo",
            "version": "1.0.0",
            "scripts": {
                "preversion": "node check.cjs",
                "version": "node check.cjs",
                "postversion": "node check.cjs"
            }
        });
        fs::write(target.join("package.json"), pkg.to_string()).unwrap();
        fs::write(
            target.join("check.cjs"),
            r#"const fs = require('fs')
const e = process.env
const values = [
  e.npm_command, e.npm_old_version, e.npm_new_version, e.npm_config_user_agent,
  fs.realpathSync(e.npm_config_local_prefix) === fs.realpathSync(e.INIT_CWD)
]
fs.writeFileSync(e.npm_lifecycle_event + '.json', JSON.stringify(values))
"#,
        )
        .unwrap();
        let mut args = vec!["--no-git-tag-version", "--user-agent", "scope/{workspaces}"];
        if selected {
            args.extend(["--workspace=demo", "--no-workspaces-update"]);
        }
        args.push("2.0.0");
        run(root, &args, true);
        for file in ["preversion.json", "version.json", "postversion.json"] {
            assert_eq!(
                read(&target, file),
                json!([
                    "version",
                    "1.0.0",
                    "2.0.0",
                    format!("scope/{selected}"),
                    true
                ])
            );
        }
    }
}

// npm/cli lib/commands/version.js skips BaseCommand's unknown-key check
// while retaining the effective user and global release defaults.
#[test]
fn explicit_version_config_paths_control_release_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let user = root.join("user.conf");
    let global = root.join("global.conf");
    fs::write(&global, "tag-version-prefix=release-\npreid=alpha\n").unwrap();
    let settings = "preid=beta\nignore-scripts=true\nunknown-demo=true\n";
    fs::write(&user, settings).unwrap();
    let pkg = json!({
        "name": "demo",
        "version": "1.0.0",
        "scripts": { "preversion": "echo changed > marker" }
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["version", "preminor", "--strict-npmrc", "--userconfig"])
        .arg(&user)
        .arg(format!("--globalconfig={}", global.display()))
        .arg("--no-git-tag-version")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.trim(), "release-1.1.0-beta.0");
    assert_eq!(read(root, "package.json")["version"], "1.1.0-beta.0");
    assert!(!root.join("marker").exists());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("unknown-demo"));
}

// npm/cli 7acc3775 workspaces/libnpmversion/test/version.js "same version,
// is allowed" and workspaces/config/lib/set-envs.js. Release switches are
// configuration for other lifecycle commands too, never positional data.
#[test]
fn release_flags_reach_version_run_restart_and_install_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name":"demo","version":"1.0.0",
        "scripts":{"version":"node probe.cjs","start":"node probe.cjs","install":"node probe.cjs"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let probe = r#"const e = process.env
const row = [e.npm_config_allow_same_version, e.npm_config_git_tag_version,
  e.npm_config_commit_hooks, e.npm_config_sign_git_commit, e.npm_config_sign_git_tag,
  e.npm_config_save, e.npm_config_workspaces_update, e.npm_config_package_lock]
require('fs').writeFileSync('observed', JSON.stringify([...row, ...process.argv.slice(2)]))"#;
    fs::write(root.join("probe.cjs"), probe).unwrap();
    for command in ["version", "run", "restart", "install"] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true");
        if command == "restart" {
            cmd.args(["restart", "--silent", "--", "--no-git-tag-version"]);
        } else if command == "version" {
            cmd.args(["--git-tag-version", "false", "version", "1.0.0"])
                .arg("--silent");
        } else {
            cmd.args(["--no-git-tag-version", command, "--silent"]);
            if command == "run" {
                cmd.arg("version");
            }
        }
        let out = cmd
            .args([
                "--allow-same-version",
                "--no-commit-hooks",
                "--sign-git-commit",
                "--sign-git-tag",
                "--no-save",
                "--no-workspaces-update",
                "--no-package-lock",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{command}: {out:?}");
        let expected = json!(["true", "", "", "true", "true", "", "", ""]);
        assert_eq!(read(root, "observed"), expected, "{command}");
        fs::remove_file(root.join("observed")).unwrap();
    }
}

#[test]
fn version_string_options_use_nopt_negation_and_separator_rules() {
    // npm/cli 7acc3775, workspaces/libnpmversion/test/version.js "pre with
    // preid", extended through the CLI's nopt String option handling.
    for (flags, expected, version) in [
        (
            &["--no-preid", "--no-tag-version-prefix"][..],
            "false1.1.0-false.0",
            "1.1.0-false.0",
        ),
        (
            &["--no-preid", "false", "--tag-version-prefix", "-"],
            "-1.1.0-true.0",
            "1.1.0-true.0",
        ),
        (&["--preid", "--"], "v1.1.0-true.0", "1.1.0-true.0"),
        // workspaces/config/lib/parse-field.js uses String.trim() on
        // both inline and separate operands after nopt scans the argv.
        (
            &["--preid", "\u{feff}beta", "--tag-version-prefix= rel- "],
            "rel-1.1.0-beta.0",
            "1.1.0-beta.0",
        ),
        // lib/utils/format.js escapes controls at display time only.
        (
            &["--tag-version-prefix=v\x07\x1b[2J\r\n>>", "--preid=rc"],
            "v^G^[[2J\n>>1.1.0-rc.0",
            "1.1.0-rc.0",
        ),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"p","version":"1.0.0"}"#,
        )
        .unwrap();
        let mut args = vec!["preminor", "--no-git-tag-version"];
        args.extend_from_slice(flags);
        assert_eq!(run(root, &args, true), expected);
        assert_eq!(read(root, "package.json")["version"], version);
    }
}

// npm/cli 7acc3775 workspaces/libnpmversion/test/version.js "invalid
// version", extended to semver.clean(current) before the release hooks.
#[test]
fn malformed_current_versions_stop_before_hooks_and_lockfile_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let file = root.join("package.json");
    let lock = root.join("package-lock.json");
    let before = r#"{"lockfileVersion":3,"version":"1.0.0"}"#;
    fs::write(&lock, before).unwrap();
    for value in [json!(42), json!(true), json!([]), json!({})] {
        let pkg = json!({
            "name": "app",
            "version": value,
            "scripts": {"preversion": "echo started > seen"}
        });
        let bytes = pkg.to_string();
        fs::write(&file, &bytes).unwrap();
        for request in ["patch", "2.0.0"] {
            let out = run(root, &[request, "--json", "--no-git-tag-version"], false);
            let report: Value = serde_json::from_str(&out).unwrap();
            assert_eq!(report["error"]["summary"], "version.trim is not a function");
            assert_eq!(fs::read_to_string(&file).unwrap(), bytes);
            assert_eq!(fs::read_to_string(&lock).unwrap(), before);
            assert!(!root.join("seen").exists());
        }
    }
    for value in [json!(null), json!(false), json!(0), json!("")] {
        let pkg = json!({"name":"app","version":value});
        fs::write(&file, pkg.to_string()).unwrap();
        let out = run(root, &["patch", "--no-git-tag-version"], true);
        assert_eq!(out, "v0.0.1");
        assert_eq!(read(root, "package.json")["version"], "0.0.1");
    }
}

// npm/cli 7acc3775 workspaces/libnpmversion/test/version.js "covers
// lockfile with packages[""] and git dir missing a lockfile". A parse
// error also leaves lockUpdated false in lib/version.js.
#[test]
fn version_skips_an_unparseable_lock_without_skipping_the_release_hook() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name": "app",
        "version": "1.0.0",
        "scripts": {"version": "echo started > seen"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let lock = root.join("package-lock.json");
    let bytes = "not valid json\n";
    fs::write(&lock, bytes).unwrap();
    run(root, &["patch", "--no-git-tag-version"], true);
    assert_eq!(read(root, "package.json")["version"], "1.0.1");
    assert_eq!(fs::read_to_string(lock).unwrap(), bytes);
    assert!(root.join("seen").is_file());
}

#[cfg(unix)]
#[test]
fn version_rejects_a_symlinked_lock_even_when_its_target_is_invalid() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"name":"app","version":"1.0.0"}"#;
    let file = root.join("package.json");
    fs::write(&file, pkg).unwrap();
    fs::write(root.join("other"), "invalid").unwrap();
    std::os::unix::fs::symlink("other", root.join("package-lock.json")).unwrap();
    run(root, &["patch", "--no-git-tag-version"], false);
    assert_eq!(fs::read_to_string(file).unwrap(), pkg);
    assert_eq!(fs::read_to_string(root.join("other")).unwrap(), "invalid");
}

// npm/cli 7acc3775 lib/commands/version.js passes flatOptions to
// libnpmversion. Exercise script-shell and its nullable nopt resets
// in an actual preversion hook.
#[test]
fn release_hooks_receive_the_effective_cli_shell_and_its_resets() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name":"app","version":"1.0.0",
        "scripts":{"preversion":"node probe.cjs"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        root.join("probe.cjs"),
        "require('fs').writeFileSync('shell', process.env.npm_config_script_shell || '')",
    )
    .unwrap();
    let shell = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
    for (args, expected) in [
        (&["--script-shell", shell][..], shell),
        (&["--script-shell=missing", "--script-shell=false"], ""),
        (&["--script-shell=missing", "--script-shell", "null"], ""),
        (&["--script-shell=missing", "--no-script-shell"], ""),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env_remove("npm_config_script_shell")
            .args(["version", "patch", "--no-git-tag-version"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let file = root.join("shell");
        assert_eq!(fs::read_to_string(&file).unwrap(), expected, "{args:?}");
        fs::remove_file(file).unwrap();
    }
}

// npm/cli 7acc3775 lib/commands/version.js, workspaces/config/lib/set-envs.js
// and libnpmversion's "preversion" lifecycle. if-present has envExport false.
#[test]
fn version_accepts_shared_preferences_and_exports_only_lifecycle_options() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name":"app","version":"1.0.0",
        "scripts":{"preversion":"node probe.cjs"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let probe = r#"const e = process.env
const row = [e.npm_config_foreground_scripts, e.npm_config_update_notifier,
  e.npm_config_if_present, e.npm_config_prefer_offline, e.npm_config_bin_links,
  e.npm_config_unicode]
require('fs').writeFileSync('observed', JSON.stringify(row))"#;
    fs::write(root.join("probe.cjs"), probe).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env_remove("npm_config_if_present")
        .env_remove("npm_config_unicode")
        .env_remove("NPM_CONFIG_UNICODE")
        .env("LC_ALL", "C")
        .args([
            "--foreground-scripts",
            "true",
            "version",
            "patch",
            "--no-git-tag-version",
            "--no-progress",
            "--no-update-notifier",
            "--unicode",
            "true",
            "--production",
            "null",
            "--no-optional=null",
            "--if-present",
            "--prefer-offline",
            "--no-bin-links",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let expected = json!(["true", "", null, "true", "", "true"]);
    assert_eq!(read(root, "observed"), expected);
    assert_eq!(read(root, "package.json")["version"], "1.0.1");
}

// npm/cli 7acc3775 test/lib/commands/version.js "no args" and "--json
// option". Only output.standard receives util.inspect color styling.
#[test]
fn version_report_colors_values_only_for_forced_human_output() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"name":"fixture","version":"3.2.1"}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    let report = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    for args in [
        &["version", "--color=always"][..],
        &["--color", "always", "version"],
        &["version", "--color", "always"],
        &["version", "--json", "false", "--color=always"],
        &["version", "--no-json", "--json=false", "--color=always"],
    ] {
        let text = report(args);
        assert!(text.contains("fixture: \x1b[32m'3.2.1'\x1b[39m"), "{text}");
    }
    let plain = report(&["version", "--color=always", "--no-color"]);
    assert!(plain.contains("fixture: '3.2.1'"), "{plain}");
    assert!(!plain.contains('\x1b'));
    let data = report(&["version", "--json", "--color=always"]);
    let result: Value = serde_json::from_str(&data).unwrap();
    assert_eq!(result["fixture"], "3.2.1");
}

// npm/cli@7acc3775 test/lib/commands/version.js, "failure reading
// package.json". A parsed null differs from a failed read or parse.
#[test]
fn version_list_distinguishes_null_from_other_falsy_values() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("package.json");
    for raw in ["null", "false", "0", r#""""#, "\u{feff}{}"] {
        fs::write(&path, raw).unwrap();
        let out = run(tmp.path(), &["--json"], raw != "null");
        let body: Value = serde_json::from_str(&out).unwrap();
        if raw == "null" {
            let summary = "Cannot read properties of null (reading 'name')";
            assert_eq!(body, json!({"error":{"summary":summary,"detail":""}}));
        } else {
            assert!(body["npm"].is_string(), "{body}");
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
    }
}
