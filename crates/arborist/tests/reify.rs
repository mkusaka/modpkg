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

#[test]
fn omit_unsupported_optional_platform_and_keep_lock_unchanged() {
    let p = Project::new("platform");
    let mut lock = lockfile();
    lock["packages"]["node_modules/a"]["os"] = json!(["impossible"]);
    p.write(&lock);
    let err =
        p.0.reify(|_, _| panic!("unexpected extraction"))
            .unwrap_err();
    assert_eq!(err.code, "EBADPLATFORM");
    p.assert_preserved();
    let root = json!({"optionalDependencies":{"a":"^1"}});
    lock["packages"][""] = root.clone();
    lock["packages"]["node_modules/a"]["optional"] = json!(true);
    fs::write(p.0.path.join("package.json"), root.to_string()).unwrap();
    p.write(&lock);
    let installed = p.0.reify(|_, _| panic!("unexpected extraction")).unwrap();
    assert_eq!(installed.inventory.iter().len(), 1);
    assert!(!p.0.path.join("node_modules/a").exists());
    assert_eq!(
        fs::read_to_string(p.0.path.join("package-lock.json")).unwrap(),
        lock.to_string()
    );
}

#[test]
fn failing_optional_descendant_removes_its_branch() {
    let p = Project::new("failed-branch");
    let root = json!({"optionalDependencies":{"a":"^1"}});
    fs::write(p.0.path.join("package.json"), root.to_string()).unwrap();
    let tree=Arborist::build_ideal_tree(root,|edge|{
        let mut manifest=json!({"name":edge.name,"version":"1.0.0","resolved":"https://registry.example/fixture","integrity":"sha512-fixture"});
        if edge.name=="a"{manifest["dependencies"]=json!({"b":"*"});}
        Ok(manifest)
    }).unwrap();
    let lock = tree.lockfile_v3().unwrap();
    assert_eq!(lock["packages"]["node_modules/b"]["optional"], true);
    let installed =
        p.0.reify_tree(tree, Default::default(), |node, dest| {
            if node.name == "b" {
                return Err(Error::new("EFETCH", "offline"));
            }
            fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
            Ok(())
        })
        .unwrap();
    assert_eq!(installed.inventory.iter().len(), 1);
    assert!(!p.0.path.join("node_modules/a").exists());
    assert!(!p.0.path.join("node_modules/b").exists());
}
