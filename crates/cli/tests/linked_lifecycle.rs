//! Real lifecycle hooks against the physical linked tree and rollback swaps.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn invoke(root: &Path, args: &[&str], fail: bool) -> Vec<u8> {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    cmd.current_dir(root).args(args);
    if fail {
        cmd.env("MOD_TEST_FAIL_LINKED", "1");
    }
    let out = cmd.output().unwrap();
    assert_eq!(out.status.success(), !fail, "{args:?}: {out:?}");
    if fail {
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("ELIFECYCLE"),
            "{out:?}"
        );
    }
    out.stdout
}

fn fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/package.json"),json!({"name":"demo","version":"1.0.0","scripts":{"install":"node hook.cjs"},"bin":{"demo":"tool.js"}}).to_string()).unwrap();
    fs::write(
        root.join("src/tool.js"),
        "#!/usr/bin/env node\nconsole.log('ok')\n",
    )
    .unwrap();
    fs::write(
        root.join("src/hook.cjs"),
        r#"
const fs = require('node:fs')
fs.writeFileSync('ran', process.cwd())
fs.appendFileSync('runs', 'x')
if (process.env.MOD_TEST_FAIL_LINKED) process.exit(9)
"#,
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        json!({"name":"app","version":"1.0.0","dependencies":{"demo":"file:demo-1.0.0.tgz"}})
            .to_string(),
    )
    .unwrap();
    invoke(root, &["pack", "./src", "--ignore-scripts"], false);
    tmp
}

#[test]
fn linked_scripts_run_inside_the_store_and_failure_restores_the_previous_tree() {
    let tmp = fixture();
    let root = tmp.path();
    let opts = [
        "install",
        "--offline",
        "--no-audit",
        "--no-fund",
        "--install-strategy=linked",
        "--dangerously-allow-all-scripts",
    ];
    invoke(root, &opts, false);
    let link = root.join("node_modules/demo");
    assert!(link.is_symlink());
    let path = link.canonicalize().unwrap();
    assert!(path.starts_with(root.join("node_modules/.store").canonicalize().unwrap()));
    assert_eq!(
        Path::new(&fs::read_to_string(link.join("ran")).unwrap())
            .canonicalize()
            .unwrap(),
        path
    );
    let hidden = root.join("node_modules/.package-lock.json");
    let original = fs::read(&hidden).unwrap();
    fs::write(link.join("before"), "existing installation").unwrap();
    // Change the requested archive so rollback is exercised during a real
    // replacement. An unchanged linked package must skip its install hook.
    fs::copy(root.join("demo-1.0.0.tgz"), root.join("other.tgz")).unwrap();
    let pkg = root.join("package.json");
    let mut next: Value = serde_json::from_slice(&fs::read(&pkg).unwrap()).unwrap();
    next["dependencies"]["demo"] = "file:other.tgz".into();
    fs::write(pkg, next.to_string()).unwrap();
    invoke(root, &opts, true);
    assert_eq!(fs::read(hidden).unwrap(), original);
    assert_eq!(
        fs::read_to_string(link.join("before")).unwrap(),
        "existing installation"
    );
}

#[test]
fn linked_ci_reports_store_paths_and_reinstall_is_quiet() {
    let tmp = fixture();
    let root = tmp.path();
    let run = |cmd| -> Value {
        serde_json::from_slice(&invoke(
            root,
            &[
                cmd,
                "--offline",
                "--no-audit",
                "--no-fund",
                "--install-strategy=linked",
                "--ignore-scripts",
                "--json",
            ],
            false,
        ))
        .unwrap()
    };
    assert_eq!(run("install")["added"], 1);
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    let ci = run("ci");
    assert_eq!(ci["added"], 1);
    let path = Path::new(ci["add"][0]["path"].as_str().unwrap());
    assert_eq!(
        path.canonicalize().unwrap(),
        root.join("node_modules/demo").canonicalize().unwrap()
    );
    assert!(!path.join("ran").exists());
    let hidden = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
    let again = run("install");
    for field in ["added", "removed", "changed"] {
        assert_eq!(again[field], 0, "{again}");
    }
    assert_eq!(
        fs::read(root.join("node_modules/.package-lock.json")).unwrap(),
        hidden
    );
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
}

#[test]
fn unchanged_store_keeps_build_outputs_while_missing_bins_trigger_repair() {
    let tmp = fixture();
    let root = tmp.path();
    let opts = [
        "install",
        "--offline",
        "--no-audit",
        "--no-fund",
        "--install-strategy=linked",
        "--dangerously-allow-all-scripts",
    ];
    let pkg = root.join("package.json");
    let mut app: Value = serde_json::from_slice(&fs::read(&pkg).unwrap()).unwrap();
    app["scripts"]["install"] = "node -e \"require('fs').appendFileSync('root-runs','x')\"".into();
    fs::write(pkg, app.to_string()).unwrap();
    invoke(root, &opts, false);
    let link = root.join("node_modules/demo");
    let hidden = root.join("node_modules/.package-lock.json");
    let original = fs::read_to_string(&hidden).unwrap();
    assert!(original.contains("\"integrity\""));
    let marker = link.join("generated");
    fs::write(&marker, "build output").unwrap();
    for _ in 0..2 {
        invoke(root, &opts, false);
        assert_eq!(fs::read_to_string(&marker).unwrap(), "build output");
        assert_eq!(fs::read_to_string(link.join("runs")).unwrap(), "x");
        assert!(
            !fs::read_to_string(&hidden)
                .unwrap()
                .contains("\"integrity\"")
        );
    }
    assert_eq!(
        fs::read_to_string(root.join("root-runs")).unwrap(),
        "xxxxxx"
    );
    let physical = link.canonicalize().unwrap();
    for modules in [
        root.join("node_modules"),
        physical.parent().unwrap().to_owned(),
    ] {
        let bin = modules.join(".bin/demo");
        fs::remove_file(&bin).unwrap();
        invoke(root, &opts, false);
        assert!(bin.exists());
    }
    fs::write(&marker, "ci must remove this").unwrap();
    let mut ci = opts;
    ci[0] = "ci";
    invoke(root, &ci, false);
    assert!(!marker.exists());
}

#[cfg(unix)]
#[test]
fn linked_reuse_never_follows_replaced_store_or_package_links() {
    use std::os::unix::fs::symlink;
    let tmp = fixture();
    let root = tmp.path();
    let opts = [
        "install",
        "--offline",
        "--ignore-scripts",
        "--install-strategy=linked",
    ];
    invoke(root, &opts, false);
    let modules = root.join("node_modules");
    let link = modules.join("demo");
    let outside = root.join("unrelated");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), "private data").unwrap();
    fs::remove_file(&link).unwrap();
    symlink(&outside, &link).unwrap();
    invoke(root, &opts, false);
    assert!(link.join("tool.js").is_file());
    let store = modules.join(".store");
    fs::remove_dir_all(&store).unwrap();
    symlink(&outside, &store).unwrap();
    invoke(root, &opts, false);
    assert!(!store.is_symlink());
    assert!(link.join("tool.js").is_file());
    assert_eq!(
        fs::read_to_string(outside.join("keep")).unwrap(),
        "private data"
    );
}

// Recorded with npm 12.2.3. The linked strategy includes a synthetic root
// in the rebuild queue only when all scripts are explicitly enabled.
#[test]
fn linked_owner_rebuild_requires_explicit_script_override() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let events = [
        "preinstall",
        "install",
        "postinstall",
        "prepublish",
        "preprepare",
        "prepare",
        "postprepare",
    ];
    let mut pkg = json!({"name":"app","version":"1.0.0","scripts":{}});
    for event in events {
        pkg["scripts"][event] = format!("echo {event} >> events").into();
    }
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let file = root.join("events");
    let normal = events.join(" ");
    let doubled = "preinstall preinstall install postinstall install postinstall prepublish preprepare prepare postprepare";
    for (cmd, strategy, enable, ignore, expected) in [
        ("install", "linked", true, false, doubled),
        ("install", "linked", true, false, doubled),
        ("ci", "linked", true, false, doubled),
        ("install", "linked", false, false, normal.as_str()),
        ("install", "linked", true, true, ""),
        ("install", "hoisted", true, false, normal.as_str()),
    ] {
        let mut args = vec![
            cmd,
            "--install-strategy",
            strategy,
            "--no-audit",
            "--offline",
            "--no-fund",
        ];
        if enable {
            args.push("--dangerously-allow-all-scripts");
        }
        if ignore {
            args.push("--ignore-scripts");
        }
        fs::write(&file, "").unwrap();
        invoke(root, &args, false);
        assert_eq!(
            fs::read_to_string(&file)
                .unwrap()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
            expected,
            "{args:?}"
        );
    }
}
