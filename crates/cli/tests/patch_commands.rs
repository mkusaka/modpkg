//! Offline protocol checks from npm/cli test/lib/commands/patch.js.
use serde_json::json;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(root: &Path, args: &[&str], ok: bool) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .env("npm_config_offline", "true")
        .env("npm_config_registry", "https://registry.invalid/")
        .env("npm_config_cache", root.join("cache"))
        .env("HOME", root)
        .env("USERPROFILE", root)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?}: {out:?}");
    out
}

fn cache(root: &Path, url: &str, data: &[u8]) -> String {
    let path = root.join("cache/_cacache");
    let sri = modpkg_ssri::from_data(data, "sha512").unwrap();
    let digest = modpkg_ssri::Integrity::parse(&sri.to_string()).unwrap();
    modpkg_cacache::write(&path, &digest, data).unwrap();
    modpkg_cacache::entry_index::record(&path, url, &digest, data.len()).unwrap();
    digest.to_string()
}

use serde_json::Value;

fn fixture() -> tempfile::TempDir {
    registry_fixture(false)
}
fn registry_fixture(gyp: bool) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::write(
        p.join("package.json"),
        json!({"name":"host","version":"1.0.0","dependencies":{"foo":"1.0.0"}}).to_string(),
    )
    .unwrap();
    fs::create_dir(p.join("source")).unwrap();
    if gyp {
        fs::write(p.join("source/binding.gyp"), "{}").unwrap();
    }
    let mut pack = json!({"name":"foo","dist-tags":{"latest":"2.0.0"},"versions":{}});
    for (version, text) in [("1.0.0", "a\nb\nc\n"), ("2.0.0", "a\nb\nCC\n")] {
        let mut manifest = json!({"name":"foo","version":version});
        fs::write(p.join("source/package.json"), manifest.to_string()).unwrap();
        fs::write(p.join("source/index.js"), text).unwrap();
        run(p, &["pack", "./source", "--ignore-scripts"], true);
        let file = format!("foo-{version}.tgz");
        let url = format!("https://registry.invalid/foo/-/{file}");
        let digest = cache(p, &url, &fs::read(p.join(file)).unwrap());
        manifest["dist"] = json!({"tarball":url,"integrity":digest});
        pack["versions"][version] = manifest;
    }
    cache(
        p,
        "https://registry.invalid/foo",
        pack.to_string().as_bytes(),
    );
    d
}
fn read(p: &Path, file: &str) -> Value {
    serde_json::from_slice(&fs::read(p.join(file)).unwrap()).unwrap()
}
fn patch(p: &Path, args: &[&str]) -> (String, String) {
    let mut all = vec!["patch", "--ignore-scripts"];
    all.extend_from_slice(args);
    let out = run(p, &all, true);
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}
fn install(p: &Path) {
    run(p, &["install", "--ignore-scripts", "--no-audit"], true);
}
fn add(p: &Path, name: &str, dir: &str, v: &str) {
    let (msg, _) = patch(p, &["add", name, "--edit-dir", dir]);
    assert!(msg.contains("You can now edit the following directory:"));
    assert_eq!(read(p, &format!("{dir}/package.json"))["version"], v);
}
#[test]
fn add_targets() {
    let d = fixture();
    let p = d.path();
    add(p, "foo@1.0.0", "exact", "1.0.0");
    add(p, "foo@^2.0.0", "range", "2.0.0");
    assert!(!p.join("node_modules").exists());
    install(p);
    add(p, "foo@^1", "installed", "1.0.0");
    fs::write(p.join("package.json"), r#"{"name":"host"}"#).unwrap();
    fs::remove_file(p.join("package-lock.json")).unwrap();
    add(p, "foo", "edgeless", "1.0.0");
}

#[test]
fn replace_only_explicit_edit() {
    let d = fixture();
    let p = d.path();
    install(p);
    fs::create_dir(p.join("reuse-edit")).unwrap();
    let stale = p.join("reuse-edit/stale.txt");
    fs::write(&stale, "old").unwrap();
    for dir in [".", "..", "node_modules/foo", "reuse-edit/..", ".git"] {
        let out = run(
            p,
            &[
                "patch",
                "add",
                "foo",
                "--edit-dir",
                dir,
                "--ignore-existing",
            ],
            false,
        );
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("EPATCHUNSAFE"),
            "{out:?}"
        );
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(p.join("reuse-edit"), p.join("alias")).unwrap();
        run(
            p,
            &[
                "patch",
                "add",
                "foo",
                "--edit-dir",
                "alias",
                "--ignore-existing",
            ],
            false,
        );
    }
    run(
        p,
        &[
            "patch",
            "add",
            "foo@3.0.0",
            "--edit-dir",
            "reuse-edit",
            "--ignore-existing",
        ],
        false,
    );
    assert_eq!(fs::read_to_string(&stale).unwrap(), "old");
    patch(
        p,
        &[
            "add",
            "foo",
            "--edit-dir",
            "reuse-edit",
            "--ignore-existing",
        ],
    );
    assert!(!stale.exists());
    assert_eq!(read(p, "reuse-edit/package.json")["version"], "1.0.0");
}

const PATCH: &str = "patches/foo@1.0.0.patch";

#[test]
fn commit_ignores_manifest_and_foreign_marker() {
    let d = fixture();
    let p = d.path();
    install(p);
    add(p, "foo", "edit", "1.0.0");
    let commit = || patch(p, &["commit", "edit"]).1;
    let before = fs::read(p.join("package-lock.json")).unwrap();
    assert!(commit().contains("no changes detected"));
    assert!(!p.join(PATCH).exists());
    assert!(read(p, "package.json").get("patchedDependencies").is_none());
    let mut pkg = read(p, "edit/package.json");
    pkg["description"] = json!("edited");
    fs::write(p.join("edit/package.json"), pkg.to_string()).unwrap();
    assert!(commit().contains("only package.json changed"));
    assert!(!p.join(PATCH).exists());
    assert_eq!(before, fs::read(p.join("package-lock.json")).unwrap());
    fs::write(p.join("edit/index.js"), "patched\n").unwrap();
    fs::write(
        p.join("edit/.npm-patch-update.json"),
        r#"{"name":"other-pkg","removeKey":"other-pkg@9.9.9"}"#,
    )
    .unwrap();
    assert!(commit().contains("changes to package.json are not included"));
    let diff = fs::read_to_string(p.join(PATCH)).unwrap();
    assert!(
        diff.contains("+patched") && !diff.contains("package.json") && !diff.contains("other-pkg")
    );
    assert_eq!(
        read(p, "package.json")["patchedDependencies"],
        json!({"foo@1.0.0":PATCH})
    );
    assert_eq!(
        fs::read_to_string(p.join("node_modules/foo/index.js")).unwrap(),
        "patched\n"
    );
}
fn register(p: &Path, selectors: Value) {
    let mut pkg = read(p, "package.json");
    pkg["patchedDependencies"] = selectors;
    fs::write(p.join("package.json"), pkg.to_string()).unwrap();
}

#[test]
fn remove_selectors() {
    let d = fixture();
    let p = d.path();
    install(p);
    add(p, "foo", "edit", "1.0.0");
    fs::write(p.join("edit/index.js"), "patched\n").unwrap();
    patch(p, &["commit", "edit"]);
    register(p, json!({"foo":PATCH,"foo@1.0.0":PATCH}));
    patch(p, &["rm", "foo@1.0.0"]);
    assert!(p.join(PATCH).is_file());
    assert_eq!(
        read(p, "package.json")["patchedDependencies"],
        json!({"foo":PATCH})
    );
    fs::write(p.join("patches/two.patch"), "").unwrap();
    register(
        p,
        json!({"foo@1.0.0":PATCH,"foo@2.0.0":"patches/two.patch"}),
    );
    assert!(patch(p, &["rm", "foo"]).0.contains("Removed patches:"));
    assert!(read(p, "package.json").get("patchedDependencies").is_none());
    assert!(!p.join(PATCH).exists() && !p.join("patches/two.patch").exists());
}

#[test]
fn update_destination() {
    for installed in [Some("1.0.0"), Some("2.0.0"), None] {
        let d = fixture();
        let p = d.path();
        if let Some(v) = installed {
            fs::write(
                p.join("package.json"),
                json!({"name":"host","dependencies":{"foo":v}}).to_string(),
            )
            .unwrap();
            install(p);
        }
        fs::create_dir(p.join("patches")).unwrap();
        fs::write(
            p.join(PATCH),
            "--- /dev/null\t\n+++ b/EXTRA.txt\t\n@@ -0,0 +1 @@\n+extra\n",
        )
        .unwrap();
        if installed == Some("1.0.0") {
            register(p, json!({"foo":PATCH}));
            let out = run(p, &["patch", "update", "foo"], false);
            assert!(String::from_utf8_lossy(&out.stderr).contains("EPATCHNOOP"));
        }
        let key = if installed.is_some() {
            "foo@1.0.0"
        } else {
            "foo@^1.0.0"
        };
        register(p, json!({(key):PATCH}));
        let (_, warnings) = patch(p, &["update", "foo", "--to=2.0.0"]);
        if installed == Some("1.0.0") {
            assert!(
                warnings.contains("foo@2.0.0 is not installed")
                    && warnings.contains("EPATCHUNUSED")
            );
        } else {
            assert!(!warnings.contains("is not installed"));
        }
        let after = read(p, "package.json");
        assert_eq!(
            after["patchedDependencies"]["foo@2.0.0"],
            "patches/foo@2.0.0.patch"
        );
        if installed.is_none() {
            assert_eq!(after["patchedDependencies"][key], PATCH);
        }
    }
}

#[test]
fn strict_policy_and_warning() {
    let d = fixture();
    let p = d.path();
    install(p);
    add(p, "foo", "edit", "1.0.0");
    fs::write(p.join("edit/index.js"), "patched\n").unwrap();
    let before = fs::read(p.join("package.json")).unwrap();
    let lock = fs::read(p.join("package-lock.json")).unwrap();
    let out = run(
        p,
        &[
            "patch",
            "commit",
            "edit",
            "--strict-allow-scripts",
            "--allow-scripts=foo",
        ],
        false,
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("EALLOWSCRIPTS"),
        "{out:?}"
    );
    assert_eq!(fs::read(p.join("package.json")).unwrap(), before);
    assert_eq!(fs::read(p.join("package-lock.json")).unwrap(), lock);
    assert!(!p.join("patches").exists());
    let warnings = patch(p, &["commit", "edit"]).1;
    assert!(
        warnings.contains("requires lockfileVersion 4"),
        "{warnings}"
    );
    let lock = fs::read(p.join("package-lock.json")).unwrap();
    let out = run(p, &["install", "--ignore-scripts", "--no-audit"], true);
    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("requires lockfileVersion 4"),
        "{out:?}"
    );
    assert_eq!(fs::read(p.join("package-lock.json")).unwrap(), lock);
    assert_eq!(
        read(p, "node_modules/.package-lock.json")["lockfileVersion"],
        3
    );
}

#[test]
fn skip_failures_is_install_cli_only() {
    let d = fixture();
    let p = d.path();
    install(p);
    let lock = fs::read(p.join("package-lock.json")).unwrap();
    register(p, json!({"foo@1.0.0":"fix.patch"}));
    let bad = "--- a/index.js\n+++ b/index.js\n@@ -1 +1 @@\n-a\n+AA\n--- a/missing\n+++ b/missing\n@@ -1 +1 @@\n-a\n+b\n";
    fs::write(p.join("fix.patch"), bad).unwrap();
    fs::write(p.join(".npmrc"), "ignore-patch-failures=true\n").unwrap();
    let out = run(p, &["install", "--ignore-scripts"], false);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("EPATCHFAILED"),
        "{out:?}"
    );
    let skip = [
        "install",
        "--ignore-scripts",
        "--ignore-patch-failures",
        "--no-audit",
    ];
    let out = run(p, &skip, true);
    let warn = String::from_utf8_lossy(&out.stderr);
    assert!(
        warn.contains("out of sync and `npm ci` will fail"),
        "{out:?}"
    );
    assert!(!warn.contains("requires lockfileVersion 4"));
    assert_eq!(fs::read(p.join("package-lock.json")).unwrap(), lock);
    assert_eq!(
        fs::read_to_string(p.join("node_modules/foo/index.js")).unwrap(),
        "a\nb\nc\n"
    );
    let out = run(p, &["ci", "--ignore-scripts"], false);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("does not record"),
        "{out:?}"
    );
    fs::write(
        p.join("fix.patch"),
        "--- /dev/null\n+++ b/../external\n@@ -0,0 +1 @@\n+text\n",
    )
    .unwrap();
    let out = run(p, &skip, false);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("EPATCHUNSAFE"),
        "{out:?}"
    );
    fs::remove_file(p.join("fix.patch")).unwrap();
    let out = run(p, &skip, false);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("EPATCHNOTFOUND"),
        "{out:?}"
    );
}

#[test]
fn late_strict_rollback() {
    let d = registry_fixture(true);
    let p = d.path();
    install(p);
    add(p, "foo", "edit", "1.0.0");
    fs::write(p.join("edit/index.js"), "patched\n").unwrap();
    let files = || {
        [
            "package.json",
            "package-lock.json",
            PATCH,
            "node_modules/foo/index.js",
        ]
        .map(|path| fs::read(p.join(path)).ok())
    };
    let before = files();
    let out = run(
        p,
        &["patch", "commit", "edit", "--strict-allow-scripts"],
        false,
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("ESTRICTALLOWSCRIPTS"),
        "{out:?}"
    );
    assert_eq!(files(), before);
    assert!(!p.join(PATCH).exists());
    assert!(p.join("edit/index.js").is_file());

    // Create a registered patch with script execution disabled, then require
    // strict review before removing it, including the implicit node-gyp hook.
    patch(p, &["commit", "edit"]);
    let patched = files();
    assert_eq!(patched[3].as_deref(), Some(b"patched\n".as_slice()));
    let out = run(p, &["patch", "rm", "foo", "--strict-allow-scripts"], false);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("ESTRICTALLOWSCRIPTS"),
        "{out:?}"
    );
    assert_eq!(files(), patched);
    fs::write(p.join("edit/index.js"), "changed again\n").unwrap();
    let out = run(
        p,
        &["patch", "commit", "edit", "--strict-allow-scripts"],
        false,
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("ESTRICTALLOWSCRIPTS"),
        "{out:?}"
    );
    assert_eq!(files(), patched);
}

#[test]
fn patch_policy_reviews_without_building() {
    for allow in [true, false] {
        for strict in [false, true] {
            let d = registry_fixture(true);
            let p = d.path();
            let mut pkg = read(p, "package.json");
            pkg["allowScripts"] = json!({"foo":allow});
            fs::write(p.join("package.json"), pkg.to_string()).unwrap();
            // A dispatch to the implicit binding.gyp install hook would
            // fail to start this shell. No native build tool is invoked.
            fs::write(p.join(".npmrc"), "script-shell=./missing-script-shell\n").unwrap();
            install(p);
            add(p, "foo", "edit", "1.0.0");
            assert!(p.join("edit/binding.gyp").is_file());
            fs::write(p.join("edit/index.js"), "patched\n").unwrap();
            let flag = format!("--strict-allow-scripts={strict}");
            run(p, &["patch", "commit", "edit", &flag], true);
            assert!(p.join(PATCH).is_file());
            let installed = p.join("node_modules/foo/index.js");
            assert_eq!(fs::read_to_string(&installed).unwrap(), "patched\n");
            run(p, &["patch", "rm", "foo", &flag], true);
            assert!(!p.join(PATCH).exists());
            assert_eq!(fs::read_to_string(&installed).unwrap(), "a\nb\nc\n");
            assert_eq!(read(p, "package.json")["allowScripts"]["foo"], allow);
        }
    }
}

#[test]
fn previous_patch_bytes() {
    let d = registry_fixture(true);
    let root = d.path();
    install(root);
    add(root, "foo", "edit", "1.0.0");
    fs::write(root.join("edit/index.js"), "patched\n").unwrap();
    fs::create_dir_all(root.join("patches")).unwrap();
    fs::write(root.join(PATCH), "previous patch bytes\n").unwrap();
    let files = || {
        [
            "package.json",
            "package-lock.json",
            PATCH,
            "node_modules/foo/index.js",
            "edit/index.js",
        ]
        .map(|path| fs::read(root.join(path)).unwrap())
    };
    let args = ["patch", "commit", "edit", "--strict-allow-scripts"];
    // A custom output directory does not imply consent to replace its contents.
    fs::create_dir(root.join("custom")).unwrap();
    let custom = root.join("custom/foo@1.0.0.patch");
    fs::write(&custom, "unrelated").unwrap();
    let mut custom_args = args.to_vec();
    custom_args.push("--patches-dir=custom");
    let before = files();
    let out = run(root, &custom_args, false);
    assert_eq!(fs::read(&custom).unwrap(), b"unrelated");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("EEXIST"),
        "{out:?}"
    );
    assert_eq!(files(), before);

    // With the exact selector registered, the patch is replaced before
    // strict review. A late failure must restore even non-diff bytes.
    register(root, json!({"foo@1.0.0":PATCH}));
    for previous in [
        b"previous patch bytes\n".as_slice(),
        b"\xffprevious\0patch\r\n".as_slice(),
    ] {
        fs::write(root.join(PATCH), previous).unwrap();
        let before = files();
        let out = run(root, &args, false);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("ESTRICTALLOWSCRIPTS"),
            "{out:?}"
        );
        assert_eq!(files(), before);
        assert!(root.join("edit").is_dir());
    }
}

// npm/cli test/lib/commands/patch.js:142. This fixture starts from a lock
// without a previous installation. The archive alone reveals the gyp hook.
#[test]
fn late_strict_new_patch_without_installed_tree() {
    strict_commit(None);
}

#[test]
fn late_strict_overwritten_patch_without_installed_tree() {
    strict_commit(Some(b"previous patch bytes\n"));
}

fn strict_commit(previous: Option<&[u8]>) {
    let d = registry_fixture(true);
    let root = d.path();
    let manifest = root.join("package.json");
    let lock = root.join("package-lock.json");
    let mut pkg = read(root, "package.json");
    pkg["dependencies"]["foo"] = "^1.0.0".into();
    let original = serde_json::to_string_pretty(&pkg)
        .unwrap()
        .replace('\n', "\r\n")
        + "\r\n";
    let archive = fs::read(root.join("foo-1.0.0.tgz")).unwrap();
    let pin = modpkg_ssri::from_data(&archive, "sha512")
        .unwrap()
        .to_string();
    let locked = json!({
        "name":"host","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{
            "":pkg,
            "node_modules/foo":{
                "version":"1.0.0",
                "resolved":"https://registry.invalid/foo/-/foo-1.0.0.tgz",
                "integrity":pin
            }
        }
    })
    .to_string();
    fs::write(&manifest, &original).unwrap();
    fs::write(&lock, &locked).unwrap();
    fs::write(root.join(".npmrc"), "script-shell=./missing-shell\n").unwrap();
    add(root, "foo@1.0.0", "edit", "1.0.0");
    let edit = root.join("edit/index.js");
    let contents = b"module.exports = \"patched\"\n";
    fs::write(&edit, contents).unwrap();
    assert!(root.join("edit/binding.gyp").is_file());
    assert!(!root.join("node_modules/foo").exists());
    if let Some(bytes) = previous {
        fs::create_dir_all(root.join("patches")).unwrap();
        fs::write(root.join(PATCH), bytes).unwrap();
    }
    let out = run(
        root,
        &["patch", "commit", "edit", "--strict-allow-scripts"],
        false,
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("ESTRICTALLOWSCRIPTS"),
        "{out:?}"
    );
    assert_eq!(fs::read(&manifest).unwrap(), original.as_bytes());
    assert_eq!(fs::read(&lock).unwrap(), locked.as_bytes());
    assert_eq!(fs::read(&edit).unwrap(), contents.as_slice());
    match previous {
        Some(bytes) => assert_eq!(fs::read(root.join(PATCH)).unwrap(), bytes),
        None => assert!(!root.join(PATCH).exists()),
    }
    assert!(!root.join("node_modules/foo").exists());
}
