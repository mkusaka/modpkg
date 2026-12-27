//! npm/cli test/lib/commands/{approve,deny}-scripts.js.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
const APPROVE: &str = "approve-scripts";
const DENY: &str = "deny-scripts";
const PENDING: &str = "--allow-scripts-pending";

fn setup(names: &[&str], policy: Value, resolved: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut pkg = json!({"name":"host","version":"1.0.0","dependencies":{}});
    if !policy.is_null() {
        pkg["allowScripts"] = policy;
    }
    let mut packages = json!({});
    for &name in names {
        pkg["dependencies"][name] = json!("*");
        let loc = format!("node_modules/{name}");
        let path = dir.path().join(&loc);
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("package.json"),
            json!({"name":name,"version":"1.0.0","scripts":{"install":"echo install"}}).to_string(),
        )
        .unwrap();
        packages[&loc] = json!({"version":"1.0.0","hasInstallScript":true});
        if resolved {
            packages[&loc]["resolved"] = json!(format!(
                "https://registry.npmjs.org/{name}/-/{}-1.0.0.tgz",
                name.rsplit('/').next().unwrap()
            ));
        }
    }
    fs::write(dir.path().join("package.json"), pkg.to_string()).unwrap();
    packages[""] = pkg;
    fs::write(
        dir.path().join("package-lock.json"),
        json!({"lockfileVersion":3,"requires":true,"packages":packages}).to_string(),
    )
    .unwrap();
    dir
}
fn run(root: &Path, args: &[&str], err: &str) -> (String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), err.is_empty(), "{args:?} {out:?}");
    let msg = String::from_utf8(out.stderr).unwrap();
    assert!(msg.contains(err), "{msg}");
    (String::from_utf8(out.stdout).unwrap(), msg)
}
fn policy(root: &Path) -> Value {
    serde_json::from_slice::<Value>(&fs::read(root.join("package.json")).unwrap()).unwrap()["allowScripts"].clone()
}
fn report(root: &Path, args: &[&str]) -> Value {
    let mut words = args.to_vec();
    words.push("--json");
    serde_json::from_str(&run(root, &words, "").0).unwrap()
}
#[test]
fn pending() {
    let d = setup(&["canvas", "sharp"], Value::Null, true);
    let root = d.path();
    for args in [
        vec![APPROVE, PENDING],
        vec![APPROVE, PENDING, "--ignore-scripts"],
    ] {
        let text = run(root, &args, "").0;
        assert!(text.starts_with("2 packages have install scripts blocked because they are not covered by allowScripts:"),"{text}");
        for name in ["canvas", "sharp"] {
            assert!(text.contains(&format!("  {name}@1.0.0 (install: echo install)")));
        }
    }
    assert_eq!(
        report(root, &[APPROVE, PENDING]),
        json!({"allowScripts":[{"name":"canvas","changes":[{"key":"canvas@1.0.0","change":"pending"}]},{"name":"sharp","changes":[{"key":"sharp@1.0.0","change":"pending"}]}]})
    );
    assert!(policy(root).is_null());
    assert_eq!(
        report(root, &[APPROVE, "canvas"]),
        json!({"allowScripts":[{"name":"canvas","changes":[{"key":"canvas@1.0.0","change":"added"}]}]})
    );
    assert_eq!(policy(root), json!({"canvas@1.0.0":true}));
    assert!(
        run(root, &[APPROVE, PENDING], "")
            .0
            .contains("1 package has install scripts")
    );
}
#[test]
fn all_and_nothing() {
    for cmd in [APPROVE, DENY] {
        let d = setup(&["canvas", "sharp"], Value::Null, true);
        let p = d.path();
        run(p, &[cmd, "--all"], "");
        assert_eq!(
            policy(p),
            if cmd == APPROVE {
                json!({"canvas@1.0.0":true,"sharp@1.0.0":true})
            } else {
                json!({"canvas":false,"sharp":false})
            }
        );
        for args in [[APPROVE, PENDING], [cmd, "--all"]] {
            assert_eq!(report(p, &args), json!({"allowScripts":[]}));
            assert_eq!(
                run(p, &args, "").0.trim(),
                "No packages with unreviewed install scripts."
            );
        }
        assert!(run(p, &[cmd, "canvas"], "").0.contains(if cmd == APPROVE {
            "Nothing to approve"
        } else {
            "Nothing to deny"
        }));
    }
}
#[test]
fn approve_specs() {
    for (name, arg) in [
        ("pkg.js", "pkg.js"),
        ("pkg.js", "pkg.js@1.0.0"),
        ("@scope/pkg", "@scope/pkg@1.0.0"),
        ("canvas", "canvas@latest"),
    ] {
        let d = setup(&[name], Value::Null, true);
        let p = d.path();
        let text = run(p, &[APPROVE, arg], "").0;
        assert_eq!(text, format!("Approved {name}:\n  added {name}@1.0.0\n"));
        assert_eq!(policy(p), json!({(format!("{name}@1.0.0")):true}));
    }
    let d = setup(&["canvas"], Value::Null, true);
    run(d.path(), &[APPROVE, "--no-allow-scripts-pin", "canvas"], "");
    assert_eq!(policy(d.path()), json!({"canvas":true}));
}
#[test]
fn deny_specs() {
    for (name, arg) in [("canvas", "canvas"), ("pkg.js", "pkg.js@1.0.0")] {
        let d = setup(&[name], Value::Null, true);
        let p = d.path();
        assert_eq!(
            report(p, &[DENY, arg, "--allow-scripts-pin"]),
            json!({"allowScripts":[{"name":name,"changes":[{"key":name,"change":"added"}]}]})
        );
        assert_eq!(policy(p), json!({(name):false}));
    }
    let d = setup(&["canvas"], json!({"canvas@1.0.0":true}), true);
    let p = d.path();
    assert!(
        run(p, &[DENY, "canvas"], "")
            .0
            .contains("removed-pinned-allow canvas@1.0.0")
    );
    assert_eq!(policy(p), json!({"canvas":false}));
    assert!(
        run(p, &[APPROVE, "canvas"], "")
            .1
            .contains("canvas is denied")
    );
    assert_eq!(policy(p), json!({"canvas":false}));
}
#[test]
fn no_resolved() {
    for arg in ["canvas", "--all"] {
        let d = setup(&["canvas"], Value::Null, false);
        let p = d.path();
        assert!(
            run(p, &[APPROVE, PENDING], "")
                .0
                .contains("  canvas (install: echo install)")
        );
        assert_eq!(
            report(p, &[APPROVE, PENDING]),
            json!({"allowScripts":[{"name":"canvas","changes":[{"key":"canvas","change":"pending"}]}]})
        );
        assert!(
            run(p, &[APPROVE, arg], "")
                .1
                .contains("no \"resolved\" URL")
        );
        assert_eq!(policy(p), json!({"canvas":true}));
        assert!(
            run(p, &[APPROVE, PENDING], "")
                .0
                .contains("No packages with unreviewed install scripts")
        );
    }
}
#[test]
fn unmatched_is_atomic() {
    let d = setup(&["canvas"], Value::Null, true);
    let p = d.path();
    for cmd in [APPROVE, DENY] {
        for arg in ["not-installed", "canvas@2.0.0", "foo@@bar", "./local-pkg"] {
            run(p, &[cmd, arg], "ENOMATCH");
        }
        let msg = run(p, &[cmd, "canvas", "not-installed"], "ENOMATCH").1;
        assert!(
            msg.contains("not-installed") && !msg.contains("canvas"),
            "{msg}"
        );
        run(p, &[cmd], "EUSAGE");
        run(p, &[cmd, "canvas", "--global"], "EGLOBAL");
    }
    run(p, &[APPROVE, PENDING, "canvas"], "EUSAGE");
    run(p, &[DENY, PENDING], "EUSAGE");
    assert!(policy(p).is_null());
}
#[test]
fn range_warning() {
    let d = setup(&["canvas"], json!({"canvas@^0.33.0":true}), true);
    let (out, err) = run(d.path(), &[APPROVE, PENDING], "");
    assert!(
        err.contains("canvas@^0.33.0") && out.contains("canvas@1.0.0"),
        "{err} {out}"
    );
}

#[test]
fn namespace_commands() {
    let cmd = "install-scripts";
    for mode in ["approve", "deny"] {
        let d = setup(&["canvas", "sharp"], Value::Null, true);
        let p = d.path();
        let before = run(p, &[cmd, "ls"], "").0;
        assert!(
            before.contains("2 packages have install scripts blocked")
                && before.contains("canvas@1.0.0")
                && before.contains("sharp@1.0.0")
        );
        run(p, &[cmd, mode, "canvas", PENDING], "");
        assert_eq!(
            policy(p),
            if mode == "approve" {
                json!({"canvas@1.0.0":true})
            } else {
                json!({"canvas":false})
            }
        );
        run(p, &[cmd, mode, "--all"], "");
        assert_eq!(
            policy(p),
            if mode == "approve" {
                json!({"canvas@1.0.0":true,"sharp@1.0.0":true})
            } else {
                json!({"canvas":false,"sharp":false})
            }
        );
        assert!(
            run(p, &[cmd, "ls"], "")
                .0
                .contains("No packages with unreviewed")
        );
    }
    let d = setup(&["canvas"], Value::Null, true);
    let p = d.path();
    for args in [
        vec![cmd],
        vec![cmd, "unknown"],
        vec![cmd, "ls", "canvas"],
        vec![cmd, "prune", "canvas"],
        vec![cmd, "prune", "--all"],
    ] {
        run(p, &args, "EUSAGE");
    }
    for verb in ["approve", "prune"] {
        run(p, &[cmd, verb, "--global"], "EGLOBAL");
    }
    run(p, &[cmd, "approve", "unknown"], "ENOMATCH");
}
#[test]
fn namespace_completion() {
    for sub in ["", "approve", "deny", "ls", "prune", "frobnicate"] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.args(["completion", "--", "mod", "install-scripts"]);
        if !sub.is_empty() {
            cmd.arg(sub);
        }
        let out = cmd
            .env("COMP_CWORD", if sub.is_empty() { "2" } else { "3" })
            .output()
            .unwrap();
        if sub == "frobnicate" {
            assert!(!out.status.success());
            assert!(
                String::from_utf8(out.stderr)
                    .unwrap()
                    .contains("frobnicate not recognized")
            );
        } else {
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                String::from_utf8(out.stdout).unwrap(),
                if sub.is_empty() {
                    "approve\ndeny\nls\nprune\n"
                } else {
                    ""
                }
            );
        }
    }
}
#[test]
fn prune_summary() {
    let d = setup(
        &["canvas", "no-scripts-pkg"],
        json!({"canvas@1.0.0":true,"gone":true,"no-scripts-pkg":false}),
        true,
    );
    let p = d.path();
    fs::write(
        p.join("node_modules/no-scripts-pkg/package.json"),
        r#"{"name":"no-scripts-pkg","version":"1.0.0"}"#,
    )
    .unwrap();
    let out = run(p, &["install-scripts", "prune"], "").0;
    assert!(
        out.contains("Removed 2 unused allowScripts entries:")
            && out.contains("gone (package not installed)")
            && out.contains("no-scripts-pkg (no install scripts)"),
        "{out}"
    );
    assert_eq!(policy(p), json!({"canvas@1.0.0":true}));
    assert_eq!(
        run(p, &["install-scripts", "prune"], "").0.trim(),
        "No unused allowScripts entries."
    );
    let d = setup(&["canvas"], json!({"canvas@0.9.0":true}), true);
    run(d.path(), &["install-scripts", "prune"], "");
    assert!(policy(d.path()).is_null());
    assert_eq!(
        run(d.path(), &["install-scripts", "prune"], "").0.trim(),
        "No unused allowScripts entries."
    );
}
#[test]
fn prune_dry_and_json() {
    let original = json!({"canvas@1.0.0":true,"gone":true});
    let d = setup(&["canvas"], original.clone(), true);
    let p = d.path();
    assert!(
        run(p, &["install-scripts", "prune", "--dry-run"], "")
            .0
            .contains("Would remove 1 unused allowScripts entry:")
    );
    assert_eq!(policy(p), original);
    assert_eq!(
        report(p, &["install-scripts", "prune"]),
        json!({"allowScripts":{"removed":[{"key":"gone","value":true,"reason":"not-installed"}],"dryRun":false}})
    );
}
#[test]
fn list_extraneous() {
    let d = setup(&["canvas"], Value::Null, true);
    let p = d.path();
    for name in ["package.json", "package-lock.json"] {
        let path = p.join(name);
        let mut v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        if name == "package.json" {
            v["dependencies"] = json!({});
        } else {
            v["packages"][""]["dependencies"] = json!({});
        }
        fs::write(path, v.to_string()).unwrap();
    }
    let text = run(p, &["install-scripts", "ls"], "").0;
    assert!(
        text.contains("1 package has install scripts blocked") && text.contains("canvas@1.0.0"),
        "{text}"
    );
    assert_eq!(
        report(p, &["install-scripts", "ls"]),
        json!({"allowScripts":[{"name":"canvas","changes":[{"key":"canvas@1.0.0","change":"pending"}]}]})
    );
    run(p, &[APPROVE, "--all"], "");
    assert!(policy(p).is_null());
}

fn save(path: &Path, v: Value) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, v.to_string()).unwrap();
}
fn load(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
fn link(target: &str, dest: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, dest).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target.replace('/', "\\"), dest).unwrap();
}
#[test]
fn multi_version() {
    for arg in ["lodash", "lodash@4.17.21", "lodash@^4"] {
        let d = setup(&["top-of-tree"], Value::Null, true);
        let p = d.path();
        let lockpath = p.join("package-lock.json");
        let mut lock = load(&lockpath);
        lock["packages"]["node_modules/top-of-tree"]["dependencies"] = json!({"lodash":"3.10.1"});
        save(
            &p.join("node_modules/top-of-tree/package.json"),
            json!({"name":"top-of-tree","version":"1.0.0"}),
        );
        for (location, version) in [
            ("node_modules/lodash", "4.17.21"),
            ("node_modules/top-of-tree/node_modules/lodash", "3.10.1"),
        ] {
            save(
                &p.join(location).join("package.json"),
                json!({"name":"lodash","version":version,"scripts":{"install":"echo install"}}),
            );
            lock["packages"][location] = json!({"version":version,"resolved":format!("https://registry.npmjs.org/lodash/-/lodash-{version}.tgz"),"hasInstallScript":true});
        }
        save(&lockpath, lock);
        let info = report(p, &[APPROVE, PENDING]);
        let a = info["allowScripts"].as_array().unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!(a[0]["name"], "lodash");
        let mut keys = a[0]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["key"].as_str().unwrap())
            .collect::<Vec<_>>();
        keys.sort();
        assert_eq!(keys, ["lodash@3.10.1", "lodash@4.17.21"]);
        run(p, &[APPROVE, arg], "");
        assert_eq!(
            policy(p),
            if arg == "lodash" {
                json!({"lodash@3.10.1":true,"lodash@4.17.21":true})
            } else {
                json!({"lodash@4.17.21":true})
            }
        );
    }
}
#[test]
fn bundled_is_excluded() {
    for parent_scripts in [true, false] {
        let d = setup(&["parent-pkg"], Value::Null, true);
        let p = d.path();
        let loc = "node_modules/parent-pkg/node_modules/inner";
        let mut parent = json!({"name":"parent-pkg","version":"1.0.0","dependencies":{"inner":"*"},"bundleDependencies":["inner"]});
        if parent_scripts {
            parent["scripts"] = json!({"install":"echo install"});
        }
        save(&p.join("node_modules/parent-pkg/package.json"), parent);
        save(
            &p.join(loc).join("package.json"),
            json!({"name":"inner","version":"1.0.0","scripts":{"install":"echo inner"}}),
        );
        let path = p.join("package-lock.json");
        let mut lock = load(&path);
        lock["packages"][loc] = json!({"version":"1.0.0","inBundle":true,"hasInstallScript":true});
        save(&path, lock);
        run(p, &[APPROVE, "inner"], "ENOMATCH");
        let (out, err) = run(p, &[APPROVE, "--all"], "");
        assert!(!err.contains("inner"));
        if !parent_scripts {
            assert!(out.contains("No packages with unreviewed install scripts"));
        }
        assert_eq!(
            policy(p),
            if parent_scripts {
                json!({"parent-pkg@1.0.0":true})
            } else {
                Value::Null
            }
        );
    }
}
#[test]
fn native_gyp() {
    let d = setup(&["native-pkg"], Value::Null, true);
    let p = d.path();
    save(
        &p.join("node_modules/native-pkg/package.json"),
        json!({"name":"native-pkg","version":"1.0.0"}),
    );
    fs::write(p.join("node_modules/native-pkg/binding.gyp"), "{}").unwrap();
    assert!(
        run(p, &[APPROVE, PENDING], "")
            .0
            .contains("native-pkg@1.0.0 (install: node-gyp rebuild)")
    );
}
#[test]
fn local_link() {
    for cmd in [APPROVE, DENY] {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        let pkg =
            json!({"name":"host","version":"1.0.0","dependencies":{"foo":"file:./local-foo"}});
        save(&p.join("package.json"), pkg.clone());
        save(
            &p.join("package-lock.json"),
            json!({"lockfileVersion":3,"packages":{"":pkg,"local-foo":{"name":"local-foo","version":"1.0.0","hasInstallScript":true},"node_modules/foo":{"resolved":"local-foo","link":true}}}),
        );
        save(
            &p.join("local-foo/package.json"),
            json!({"name":"local-foo","version":"1.0.0","scripts":{"install":"echo install"}}),
        );
        fs::create_dir(p.join("node_modules")).unwrap();
        link("../local-foo", &p.join("node_modules/foo"));
        run(p, &[cmd, "foo"], "");
        assert_eq!(policy(p), json!({"file:../local-foo":cmd==APPROVE}));
    }
}
const SLOT: &str = ".store/canvas@1.0.0-c2FsdHNhbHRzYWx0c2FsdA";
fn store_fixture(policy: Value, resolved: bool) -> tempfile::TempDir {
    let d = setup(&["canvas"], policy, resolved);
    let p = d.path();
    let modules = p.join("node_modules");
    let target = format!("{SLOT}/node_modules/canvas");
    fs::create_dir_all(modules.join(SLOT).join("node_modules")).unwrap();
    fs::rename(modules.join("canvas"), modules.join(&target)).unwrap();
    link(&target, &modules.join("canvas"));
    let lock = load(&p.join("package-lock.json"));
    let hidden = modules.join(".package-lock.json");
    save(
        &hidden,
        json!({"lockfileVersion":3,"requires":true,"packages":{
        (format!("node_modules/{SLOT}")):{},
        (format!("node_modules/{target}")):lock["packages"]["node_modules/canvas"],
        "node_modules/canvas":{"resolved":format!("node_modules/{target}"),"link":true}
        }}),
    );
    fs::OpenOptions::new()
        .write(true)
        .open(hidden)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
        .unwrap();
    d
}
#[test]
fn linked_registry() {
    for (cmd, arg, resolved) in [
        (APPROVE, "canvas", true),
        (APPROVE, "--all", true),
        (DENY, "canvas", true),
        (APPROVE, "canvas", false),
    ] {
        let d = store_fixture(Value::Null, resolved);
        let p = d.path();
        run(p, &[cmd, arg], "");
        assert_eq!(
            policy(p),
            if cmd == DENY {
                json!({"canvas":false})
            } else if resolved {
                json!({"canvas@1.0.0":true})
            } else {
                json!({"canvas":true})
            }
        );
        assert_eq!(report(p, &[APPROVE, PENDING]), json!({"allowScripts":[]}));
    }
    let d = store_fixture(
        json!({"canvas@1.0.0":true,(format!("file:{SLOT}/node_modules/canvas")):true}),
        true,
    );
    let out = run(d.path(), &["install-scripts", "prune"], "").0;
    assert!(out.contains("file:.store") && out.contains("(package not installed)"));
    assert_eq!(policy(d.path()), json!({"canvas@1.0.0":true}));
}
#[test]
fn stale_store_denials() {
    for missing in [true, false] {
        let original = json!({"canvas":true,"canvas@1.0.0":false});
        let d = store_fixture(original.clone(), true);
        let hidden = d.path().join("node_modules/.package-lock.json");
        if missing {
            fs::remove_file(hidden).unwrap();
        } else {
            fs::OpenOptions::new()
                .write(true)
                .open(hidden)
                .unwrap()
                .set_modified(std::time::SystemTime::UNIX_EPOCH)
                .unwrap();
        }
        let nodes = modpkg_arborist::Arborist::new(d.path())
            .install_scripts()
            .unwrap();
        let n = nodes.iter().find(|n| n.name == "canvas").unwrap();
        assert!(n.version.is_none());
        assert_eq!(n.decision(&original), Some(false));
        run(d.path(), &["install-scripts", "prune"], "");
        assert_eq!(policy(d.path()), original);
    }
}
