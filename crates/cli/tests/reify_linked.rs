//! Ports of npm/cli workspaces/arborist/test/arborist/reify.js. Locally
//! generated archives replace network fixtures and use the same lock topology.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn write(path: &Path, value: Value) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("package.json"), value.to_string()).unwrap();
}

fn run(root: &Path, args: &[&str]) {
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .arg("--offline")
        .env("NODE_PATH", root.join("prior"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?} {output:?}");
}

fn pack(root: &Path, name: &str, version: &str) {
    write(&root.join("src"), json!({"name":name,"version":version}));
    run(root, &["pack", "./src", "--ignore-scripts"]);
}

fn workspace(root: &Path, deps: Value) {
    write(
        root,
        json!({"name":"repro","version":"1.0.0","private":true,"workspaces":["packages/*"],"dependencies":deps}),
    );
    write(
        &root.join("packages/a"),
        json!({"name":"a","version":"1.0.0"}),
    );
}

#[test]
fn lock_only_in_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    workspace(root, json!({}));
    run(
        root,
        &[
            "install",
            "--ignore-scripts",
            "--install-strategy=linked",
            "--package-lock-only",
        ],
    );
    assert!(!root.join("node_modules").exists());
    let lock: Value =
        serde_json::from_slice(&fs::read(root.join("package-lock.json")).unwrap()).unwrap();
    assert_eq!(
        lock["packages"]["node_modules/a"],
        json!({"resolved":"packages/a","link":true})
    );
    assert_eq!(lock["packages"]["packages/a"]["version"], "1.0.0");
}

#[test]
fn filter_root_and_workspace_prunes_removed_dependency() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut deps = json!({"abbrev":"file:abbrev-1.1.1.tgz","wrappy":"file:wrappy-1.0.2.tgz"});
    workspace(root, deps.clone());
    pack(root, "abbrev", "1.1.1");
    pack(root, "wrappy", "1.0.2");
    let install = |extra: &[&str]| {
        let mut args = vec!["install", "--ignore-scripts", "--install-strategy=linked"];
        args.extend_from_slice(extra);
        run(root, &args);
    };
    install(&[]);
    install(&["--workspaces=false"]);
    install(&["-w", "a", "--include-workspace-root"]);
    let linked = root.join("node_modules/abbrev");
    let removed = root.join("node_modules/wrappy");
    assert!(linked.is_symlink() && removed.is_symlink());
    deps.as_object_mut().unwrap().remove("wrappy");
    workspace(root, deps);
    install(&["--workspaces=false"]);
    assert!(!removed.is_symlink() && !removed.exists());
    assert!(linked.is_symlink() && linked.join("package.json").is_file());
}

#[test]
fn global_reinstall_keeps_shallow_layout() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    fs::create_dir_all(&prefix).unwrap();
    pack(root, "abbrev", "1.1.1");
    let mut args = vec![
        "install",
        "-g",
        "--prefix",
        prefix.to_str().unwrap(),
        "--ignore-scripts",
        "./abbrev-1.1.1.tgz",
    ];
    run(root, &args);
    args.push("--install-strategy=linked");
    run(root, &args);
    let modules = prefix.join(if cfg!(windows) {
        "node_modules"
    } else {
        "lib/node_modules"
    });
    assert_eq!(fs::read_dir(&modules).unwrap().count(), 1);
    assert!(modules.join("abbrev/package.json").is_file());
    assert!(!modules.join(".store").exists());
}

#[test]
fn scripts_prepend_store_modules_to_node_path() {
    for name in ["has-postinstall", "@scope/has-postinstall"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let archive = format!(
            "{}.tgz",
            name.trim_start_matches('@').replace('/', "-") + "-1.0.0"
        );
        write(
            root,
            json!({"name":"project","dependencies":{name:format!("file:{archive}")}}),
        );
        write(
            &root.join("src"),
            json!({"name":name,"version":"1.0.0","scripts":{"postinstall":"node hook.cjs"}}),
        );
        fs::write(
            root.join("src/hook.cjs"),
            "require('node:fs').writeFileSync('node-path',process.env.NODE_PATH || '')",
        )
        .unwrap();
        run(root, &["pack", "./src", "--ignore-scripts"]);
        run(
            root,
            &[
                "install",
                "--install-strategy=linked",
                "--dangerously-allow-all-scripts",
            ],
        );
        let payload = root.join("node_modules").join(name).canonicalize().unwrap();
        assert!(payload.starts_with(root.join("node_modules/.store").canonicalize().unwrap()));
        let path = fs::read_to_string(payload.join("node-path")).unwrap();
        let mut entries = std::env::split_paths(&path);
        let modules = payload.ancestors().nth(name.split('/').count()).unwrap();
        assert_eq!(entries.next().unwrap().canonicalize().unwrap(), modules);
        assert_eq!(entries.next().unwrap(), root.join("prior"));
    }
}

#[test]
fn optional_inert_node_is_excluded_from_store() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"optionalDependencies":{"abbrev":"1.1.1"}});
    write(root, pkg.clone());
    let dep = json!({"version":"1.1.1","resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz","integrity":"sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pOFkl6xuGrGnXn/VtTNNfNtAfZ9/1RtehkszU9qcTii0Q==","dev":true,"cpu":["not-your-cpu"]});
    fs::write(root.join("package-lock.json"),json!({"lockfileVersion":2,"requires":true,"packages":{"":pkg,"node_modules/abbrev":dep},"optionalDependencies":{"abbrev":dep}}).to_string()).unwrap();
    run(
        root,
        &["install", "--install-strategy=linked", "--ignore-scripts"],
    );
    assert!(root.join("node_modules/abbrev").symlink_metadata().is_err());
    assert!(!root.join("node_modules/.store").exists());
}

#[test]
fn global_reinstall_rejects_mismatched_manifests_and_unowned_bins() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let modules = prefix.join(if cfg!(windows) {
        "node_modules"
    } else {
        "lib/node_modules"
    });
    let target = modules.join("demo");
    let bin = prefix.join(if cfg!(windows) { "demo" } else { "bin/demo" });
    fs::create_dir_all(bin.parent().unwrap()).unwrap();
    fs::write(&bin, "unrelated command").unwrap();
    write(
        &root.join("src"),
        json!({"name":"demo","version":"2.0.0","bin":{"demo":"run.js"}}),
    );
    fs::write(root.join("src/run.js"), "#!/usr/bin/env node\n").unwrap();
    run(root, &["pack", "./src", "--ignore-scripts"]);
    for name in ["other", "demo"] {
        write(&target, json!({"name":name,"version":"1.0.0"}));
        fs::write(target.join("kept"), "existing files").unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args([
                "install",
                "-g",
                "--prefix",
                prefix.to_str().unwrap(),
                "--install-strategy",
                "linked",
                "--offline",
                "--ignore-scripts",
                "./demo-2.0.0.tgz",
            ])
            .output()
            .unwrap();
        assert!(
            !result.status.success() && String::from_utf8_lossy(&result.stderr).contains("EEXIST"),
            "{result:?}"
        );
        assert_eq!(fs::read_to_string(&bin).unwrap(), "unrelated command");
        assert_eq!(
            fs::read_to_string(target.join("kept")).unwrap(),
            "existing files"
        );
    }
}
