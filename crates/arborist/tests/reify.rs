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
        p.0.reify_with_options(
            modpkg_arborist::ReifyOptions {
                strict_allow_scripts: true,
                ..Default::default()
            },
            |_, dest| {
                fs::write(
                    dest.join("package.json"),
                    r#"{"name":"a","version":"1.0.0","scripts":{"install":"false"}}"#,
                )
                .unwrap();
                Ok(())
            },
        )
        .unwrap_err();
    assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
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

#[cfg(unix)]
#[test]
fn workspace_and_local_links_round_trip() {
    let p = Project::new("local-project");
    let root = json!({"name":"root","workspaces":["packages/*"],"dependencies":{"local":"file:./vendor/lib"}});
    fs::write(p.0.path.join("package.json"), root.to_string()).unwrap();
    for (path, pkg) in [
        (
            "packages/ui",
            json!({"name":"@scope/ui","version":"1.0.0","dependencies":{"x":"1"}}),
        ),
        ("vendor/lib", json!({"name":"local","version":"1.0.0"})),
    ] {
        let dir = p.0.path.join(path);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    let tree=p.0.build_ideal_tree_at(root,None,&[],|edge|{
        assert_eq!(edge.name,"x");
        Ok(json!({"name":"x","version":"1.0.0","integrity":"sha512-fixture","resolved":"https://registry.example/x"}))
    }).unwrap();
    let lock = tree.lockfile_v3().unwrap();
    assert_eq!(
        lock["packages"]["node_modules/@scope/ui"],
        json!({"link":true,"resolved":"packages/ui"})
    );
    assert_eq!(
        lock["packages"]["node_modules/local"],
        json!({"link":true,"resolved":"vendor/lib"})
    );
    p.write(&lock);
    let extract = |node: &modpkg_arborist::Node, dir: &std::path::Path| {
        assert_eq!(node.name, "x");
        fs::write(dir.join("package.json"), node.package.to_string()).unwrap();
        Ok(())
    };
    p.0.reify_tree(tree, Default::default(), extract).unwrap();
    p.0.reify(extract).unwrap();
    for (source, dest) in [
        ("node_modules/@scope/ui", "packages/ui"),
        ("node_modules/local", "vendor/lib"),
    ] {
        assert_eq!(
            p.0.path.join(source).canonicalize().unwrap(),
            p.0.path.join(dest).canonicalize().unwrap()
        );
    }
    assert!(p.0.path.join("node_modules/x/package.json").is_file());
}

#[test]
fn reject_directory_escape_before_reading_local_manifests() {
    let p = Project::new("local-escape");
    for spec in [
        "file:../other",
        "file:/absolute",
        "file:node_modules/a",
        "file:./x/../../y",
        "file:C:/outside",
        "file:./",
    ] {
        assert_eq!(
            p.0.local_package(spec).unwrap_err().code,
            "EINVALIDLOCATION"
        );
    }
    let pkg = json!({"dependencies":{"a":"file:vendor/a"}});
    fs::write(p.0.path.join("package.json"), pkg.to_string()).unwrap();
    let target = p.0.path.join("vendor/a");
    fs::create_dir_all(&target).unwrap();
    fs::write(
        target.join("package.json"),
        r#"{"name":"a","version":"1.0.0"}"#,
    )
    .unwrap();
    let mut lock = json!({"lockfileVersion":3,"packages":{"":pkg,"node_modules/a":{"link":true,"resolved":"../outside"},"vendor/a":{"version":"1.0.0"}}});
    p.write(&lock);
    assert_eq!(
        p.0.reify(|_, _| panic!()).unwrap_err().code,
        "EINVALIDLOCATION"
    );
    lock["packages"]["node_modules/a"]["resolved"] = json!("vendor/a");
    lock["packages"]["node_modules/a/node_modules/b"] = json!({"version":"1.0.0"});
    p.write(&lock);
    assert_eq!(
        p.0.reify(|_, _| panic!()).unwrap_err().code,
        "EINVALIDLOCATION"
    );
    p.assert_preserved();
}

#[test]
fn hidden_lockfile_only_used_if_up_to_date() {
    use modpkg_arborist::Shrinkwrap;
    let p = Project::new("hidden");
    p.write(&lockfile());
    p.0.reify(|_, dest| {
        fs::write(
            dest.join("package.json"),
            r#"{"name":"a","version":"1.0.0"}"#,
        )
        .unwrap();
        Ok(())
    })
    .unwrap();
    let actual = p.0.load_actual().unwrap();
    let hidden = Shrinkwrap::load_hidden(&p.0.path, &actual).unwrap();
    assert_eq!(hidden.version, 3);
    assert!(!hidden.packages.contains_key(""));
    assert_eq!(
        actual.inventory.get("node_modules/a").unwrap().package["integrity"],
        "sha512-fixture"
    );
    let dir = p.0.path.join("node_modules/untracked");
    fs::create_dir(&dir).unwrap();
    let changed = p.0.load_actual().unwrap();
    assert_eq!(
        Shrinkwrap::load_hidden(&p.0.path, &changed)
            .unwrap_err()
            .code,
        "ESTALE"
    );
    fs::remove_dir_all(dir).unwrap();
    fs::remove_dir_all(p.0.path.join("node_modules/a")).unwrap();
    let missing = p.0.load_actual().unwrap();
    assert_eq!(
        Shrinkwrap::load_hidden(&p.0.path, &missing)
            .unwrap_err()
            .code,
        "ESTALE"
    );
}

#[test]
fn root_file_tarball_must_match_declaration() {
    let p = Project::new("file-tarball");
    let root = json!({"dependencies":{"a":"file:./a.tgz"}});
    fs::write(p.0.path.join("package.json"), root.to_string()).unwrap();
    fs::write(p.0.path.join("a.tgz"), "fixture").unwrap();
    let tree=p.0.build_ideal_tree_at(root,None,&[],|edge|{
        assert_eq!(edge.spec,"file:./a.tgz");
        Ok(json!({"name":"a","version":"1.0.0","resolved":"file:a.tgz","integrity":"sha512-fixture"}))
    }).unwrap();
    let mut lock = tree.lockfile_v3().unwrap();
    p.write(&lock);
    p.0.reify(|node, dest| {
        assert_eq!(node.package["resolved"], "file:a.tgz");
        fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
        Ok(())
    })
    .unwrap();
    lock["packages"]["node_modules/a"]["resolved"] = json!("file:../outside.tgz");
    p.write(&lock);
    assert_eq!(
        p.0.reify(|_, _| panic!()).unwrap_err().code,
        "EINVALIDLOCATION"
    );
}

// Port of the omit matrix and peer omission from test/arborist/reify.js.
#[test]
fn dev_optional_and_peer_omissions() {
    use modpkg_arborist::{Flags, ReifyOptions};
    let p = Project::new("omit-matrix");
    let root = json!({
        "devDependencies":{"dev":"*"},
        "optionalDependencies":{"opt":"*"},
        "peerDependencies":{"peer":"*"},
        "dependencies":{"prod":"*"}
    });
    fs::write(p.0.path.join("package.json"), root.to_string()).unwrap();
    let tree = Arborist::build_ideal_tree(root, |edge| {
        let mut pkg = json!({"name":edge.name,"version":"1.0.0","resolved":"https://registry.example/fixture","integrity":"sha512-fixture"});
        if matches!(edge.name.as_str(), "dev" | "opt") {
            pkg["dependencies"] = json!({"shared":"*","prod":"*"});
        }
        Ok(pkg)
    }).unwrap();
    let lock = tree.lockfile_v3().unwrap();
    assert_eq!(lock["packages"]["node_modules/shared"]["devOptional"], true);
    p.write(&lock);
    for mask in 0..8 {
        let omit = Flags {
            dev: mask & 1 != 0,
            optional: mask & 2 != 0,
            peer: mask & 4 != 0,
            ..Default::default()
        };
        let options = ReifyOptions {
            omit,
            ..Default::default()
        };
        let installed =
            p.0.reify_with_options(options, |node, dest| {
                let mut pkg = node.package.clone();
                pkg["name"] = json!(node.name);
                fs::write(dest.join("package.json"), pkg.to_string()).unwrap();
                Ok(())
            })
            .unwrap();
        for (name, missing) in [
            ("dev", omit.dev),
            ("opt", omit.optional),
            ("peer", omit.peer),
            ("shared", omit.dev && omit.optional),
            ("prod", false),
        ] {
            let loc = format!("node_modules/{name}");
            assert_eq!(
                installed.inventory.get(&loc).is_none(),
                missing,
                "{name} with {omit:?}"
            );
            assert_eq!(p.0.path.join(loc).is_dir(), !missing);
        }
        assert_eq!(
            fs::read_to_string(p.0.path.join("package-lock.json")).unwrap(),
            lock.to_string()
        );
    }
}

#[test]
fn prune_actual_extraneous_and_dev() {
    use modpkg_arborist::{Flags, ReifyOptions};
    let p = Project::new("prune");
    let root = json!({"dependencies":{"a":"1"},"devDependencies":{"b":"1"}});
    fs::write(p.0.path.join("package.json"), root.to_string()).unwrap();
    let modules = p.0.path.join("node_modules");
    for name in ["a", "b", "@scope/c", "@scope/c/node_modules/nested"] {
        let dir = modules.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("package.json"),
            json!({"name":name,"version":"1.0.0"}).to_string(),
        )
        .unwrap();
    }
    assert_eq!(
        p.0.prune(Default::default(), true).unwrap(),
        [
            "node_modules/@scope/c",
            "node_modules/@scope/c/node_modules/nested"
        ]
    );
    assert!(modules.join("@scope/c").exists());
    let options = ReifyOptions {
        omit: Flags {
            dev: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let removed = p.0.prune(options, false).unwrap();
    assert_eq!(removed.len(), 3);
    assert!(!modules.join("@scope/c").exists());
    assert!(!modules.join("b").exists());
    assert!(modules.join("a").is_dir());
    assert!(p.0.prune(options, false).unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn prune_never_removes_link_targets_or_follows_scope_links() {
    let p = Project::new("prune-links");
    let modules = p.0.path.join("node_modules");
    let src = p.0.path.join("src");
    fs::create_dir_all(src.join("code")).unwrap();
    std::os::unix::fs::symlink("../src", modules.join("@scope")).unwrap();
    assert_eq!(
        p.0.prune(Default::default(), false).unwrap_err().code,
        "EINVALIDLOCATION"
    );
    assert!(src.join("code").exists());
    fs::remove_file(modules.join("@scope")).unwrap();
    std::os::unix::fs::symlink("../src", modules.join("extra")).unwrap();
    p.0.prune(Default::default(), false).unwrap();
    assert!(!modules.join("extra").exists());
    assert!(src.join("code").exists());
}
