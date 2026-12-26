// Additional failure-atomicity and preflight tests for the frozen install subset.
use modpkg_arborist::{Arborist, Error};
use serde_json::{json, Value};
use std::fs;

struct Project(Arborist);
impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0.path).unwrap();
    }
}
impl Project {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("modpkg-{tag}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("node_modules")).unwrap();
        fs::write(dir.join("node_modules/previous"), "old").unwrap();
        fs::write(dir.join("package.json"), r#"{"dependencies":{"a":"^1"}}"#).unwrap();
        Self(Arborist::new(dir))
    }
    fn write(&self, lock: &Value) {
        fs::write(self.0.path.join("package-lock.json"), lock.to_string()).unwrap();
    }
    fn assert_preserved(&self) {
        assert_eq!(
            fs::read_to_string(self.0.path.join("node_modules/previous")).unwrap(),
            "old"
        );
    }
}
fn lockfile() -> Value {
    json!({"lockfileVersion":3,"packages":{
        "":{"dependencies":{"a":"^1"}},
        "node_modules/a":{"version":"1.0.0","integrity":"sha512-fixture","resolved":"https://registry.example/a"}
    }})
}

#[test]
fn frozen_clean_install() {
    let p = Project::new("clean");
    let lock = lockfile();
    p.write(&lock);
    let before = fs::read(p.0.path.join("package.json")).unwrap();
    let tree =
        p.0.reify(|node, dest| {
            assert_eq!(node.name, "a");
            fs::write(
                dest.join("package.json"),
                r#"{"name":"a","version":"1.0.0"}"#,
            )
            .unwrap();
            Ok(())
        })
        .unwrap();
    assert_eq!(tree.inventory.iter().len(), 2);
    assert!(p.0.path.join("node_modules/a/package.json").exists());
    assert!(!p.0.path.join("node_modules/previous").exists());
    assert_eq!(
        fs::read_to_string(p.0.path.join("package-lock.json")).unwrap(),
        lock.to_string()
    );
    assert_eq!(fs::read(p.0.path.join("package.json")).unwrap(), before);
}

#[test]
fn extraction_failure_preserves_old_tree() {
    let p = Project::new("rollback");
    p.write(&lockfile());
    let err =
        p.0.reify(|_, _| Err(Error::new("EINTEGRITY", "corrupt archive")))
            .unwrap_err();
    assert_eq!(err.code, "EINTEGRITY");
    p.assert_preserved();
    let err =
        p.0.reify(|_, dest| {
            fs::write(
                dest.join("package.json"),
                r#"{"name":"a","version":"1.0.0","scripts":{"install":"false"}}"#,
            )
            .unwrap();
            Ok(())
        })
        .unwrap_err();
    assert_eq!(err.code, "ENOTSUP");
    p.assert_preserved();
}

#[test]
fn invalid_entries_rejected_before_extract() {
    let p = Project::new("preflight");
    for loc in [
        "/absolute",
        "node_modules/..",
        "node_modules/@../x",
        "node_modules/@s/..",
        "node_modules/a/../../outside",
        "node_modules/a\\b",
        "node_modules/a/node_modules/x/node_modules/y",
    ] {
        let mut lock = lockfile();
        lock["packages"][loc] = lock["packages"]["node_modules/a"].clone();
        p.write(&lock);
        assert_eq!(
            p.0.reify(|_, _| panic!("unexpected extraction"))
                .unwrap_err()
                .code,
            "EINVALIDLOCATION"
        );
    }
    for (key, value, code) in [
        ("link", json!(true), "ENOTSUP"),
        ("hasInstallScript", json!(true), "ENOTSUP"),
        ("version", json!("2.0.0"), "EUSAGE"),
    ] {
        let mut lock = lockfile();
        lock["packages"]["node_modules/a"][key] = value;
        p.write(&lock);
        assert_eq!(
            p.0.reify(|_, _| panic!("unexpected extraction"))
                .unwrap_err()
                .code,
            code
        );
    }
    let mut lock = lockfile();
    lock["packages"][""]["dependencies"]["a"] = json!("2");
    p.write(&lock);
    assert_eq!(
        p.0.reify(|_, _| panic!("unexpected extraction"))
            .unwrap_err()
            .code,
        "EUSAGE"
    );
    p.assert_preserved();
}

#[test]
fn ignore_scripts_still_links_bins() {
    let p = Project::new("rebuild");
    let mut lock = lockfile();
    lock["packages"]["node_modules/a"]["hasInstallScript"] = json!(true);
    lock["packages"]["node_modules/a"]["bin"] = json!({"a":"a.js"});
    p.write(&lock);
    let options = modpkg_arborist::ReifyOptions {
        ignore_scripts: true,
        ..Default::default()
    };
    p.0.reify_with_options(options, |_, dest| {
        fs::write(
            dest.join("package.json"),
            r#"{"name":"a","version":"1.0.0","bin":{"a":"a.js"},"scripts":{"install":"exit 1"}}"#,
        )
        .unwrap();
        fs::write(dest.join("a.js"), "#!/usr/bin/env node\n").unwrap();
        Ok(())
    })
    .unwrap();
    assert!(p.0.path.join("node_modules/.bin/a").is_file());
}

#[test]
fn root_lifecycle_order() {
    let p = Project::new("root-events");
    p.write(&lockfile());
    fs::write(
        p.0.path.join("package.json"),
        r#"{"dependencies":{"a":"^1"},"scripts":{
        "preinstall":"echo preinstall >> log",
        "install":"echo install >> log",
        "postinstall":"echo postinstall >> log",
        "prepublish":"echo prepublish >> log",
        "preprepare":"echo preprepare >> log",
        "prepare":"echo prepare >> log",
        "postprepare":"echo postprepare >> log"
    }}"#,
    )
    .unwrap();
    let options = modpkg_arborist::ReifyOptions {
        run_root_scripts: true,
        ..Default::default()
    };
    p.0.reify_with_options(options, |_, dest| {
        assert_eq!(
            fs::read_to_string(p.0.path.join("log")).unwrap().trim(),
            "preinstall"
        );
        fs::write(
            dest.join("package.json"),
            r#"{"name":"a","version":"1.0.0"}"#,
        )
        .unwrap();
        Ok(())
    })
    .unwrap();
    let order = fs::read_to_string(p.0.path.join("log")).unwrap();
    assert_eq!(
        order.split_whitespace().collect::<Vec<_>>(),
        [
            "preinstall",
            "install",
            "postinstall",
            "prepublish",
            "preprepare",
            "prepare",
            "postprepare"
        ]
    );
}

#[test]
fn unexpected_dependencies_fail_before_replacement() {
    let p = Project::new("manifests");
    p.write(&lockfile());
    let err =
        p.0.reify(|_, dest| {
            fs::write(
                dest.join("package.json"),
                r#"{"name":"a","version":"1.0.0","dependencies":{"b":"1"}}"#,
            )
            .unwrap();
            Ok(())
        })
        .unwrap_err();
    assert_eq!(err.code, "EINVALIDPACKAGEDATA");
    p.assert_preserved();
}
