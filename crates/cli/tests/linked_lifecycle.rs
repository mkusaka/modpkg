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
