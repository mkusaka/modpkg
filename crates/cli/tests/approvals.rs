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
