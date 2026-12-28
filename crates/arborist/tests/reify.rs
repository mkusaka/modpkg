// Additional failure-atomicity and preflight tests for the frozen install subset.
use modpkg_arborist::{Arborist, Error};
use serde_json::{json, Value};
use std::fs;

struct Project(Arborist, #[allow(dead_code)] tempfile::TempDir);
impl Project {
    fn new(tag: &str) -> Self {
        let tmp = tempfile::Builder::new()
            .prefix(&format!("modpkg-{tag}-"))
            .tempdir()
            .unwrap();
        let dir = tmp.path();
        fs::create_dir(dir.join("node_modules")).unwrap();
        fs::write(dir.join("node_modules/previous"), "old").unwrap();
        fs::write(dir.join("package.json"), r#"{"dependencies":{"a":"^1"}}"#).unwrap();
        Self(Arborist::new(dir), tmp)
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
    let preview =
        p.0.frozen_tree()
            .unwrap()
            .inert(Default::default())
            .unwrap();
    assert_eq!(preview.into_iter().collect::<Vec<_>>(), ["node_modules/a"]);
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
        let preview = tree.inert(options).unwrap();
        let installed =
            p.0.reify_with_options(options, |node, dest| {
                let mut pkg = node.package.clone();
                pkg["name"] = json!(node.name);
                fs::write(dest.join("package.json"), pkg.to_string()).unwrap();
                Ok(())
            })
            .unwrap();
        let hidden: Value = serde_json::from_slice(
            &fs::read(p.0.path.join("node_modules/.package-lock.json")).unwrap(),
        )
        .unwrap();
        for (name, missing) in [
            ("dev", omit.dev),
            ("opt", omit.optional),
            ("peer", omit.peer),
            ("shared", omit.dev && omit.optional),
            ("prod", false),
        ] {
            let loc = format!("node_modules/{name}");
            assert_eq!(preview.contains(&loc), missing);
            if missing {
                assert!(hidden["packages"].get(&loc).is_none());
            } else {
                assert_eq!(
                    hidden["packages"][&loc], lock["packages"][&loc],
                    "{loc} with {omit:?}"
                );
            }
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

// Build queue order, explicit script policy, bin linking and strict preflight
// from test/arborist/rebuild.js. The fixtures run only local shell builtins.
#[test]
fn rebuild_script_policy_and_order() {
    use modpkg_arborist::ReifyOptions;
    let p = Project::new("rebuild-policy");
    let mut lock = lockfile();
    lock["packages"]["node_modules/a"]["resolved"] =
        json!("https://registry.example/a/-/a-1.0.0.tgz");
    lock["packages"]["node_modules/a"]["hasInstallScript"] = json!(true);
    p.write(&lock);
    let manifest = json!({"name":"a","version":"1.0.0","bin":{"a":"a.js","missing":"missing.js"},
        "scripts":{"preinstall":"echo pre >> events","install":"echo install >> events","postinstall":"echo post >> events","prepare":"exit 1"}});
    let extract = |_: &modpkg_arborist::Node, dest: &std::path::Path| {
        fs::write(dest.join("package.json"), manifest.to_string()).unwrap();
        fs::write(dest.join("a.js"), "#!/usr/bin/env node\n").unwrap();
        Ok(())
    };
    let events = p.0.path.join("node_modules/a/events");
    p.0.reify(extract).unwrap();
    assert!(!events.exists());
    assert!(p.0.path.join("node_modules/.bin/a").is_file());
    assert!(!p.0.path.join("node_modules/.bin/missing").exists());
    let report = p.0.rebuild(Default::default(), &[]).unwrap();
    assert_eq!(report.unreviewed, ["node_modules/a"]);
    assert!(report.scripts_run.is_empty());
    let strict = ReifyOptions {
        strict_allow_scripts: true,
        ..Default::default()
    };
    assert_eq!(
        p.0.rebuild(strict, &[]).unwrap_err().code,
        "ESTRICTALLOWSCRIPTS"
    );
    let set_policy = |policy: Value| {
        let root = json!({"dependencies":{"a":"^1"},"allowScripts":policy});
        fs::write(p.0.path.join("package.json"), root.to_string()).unwrap();
    };
    set_policy(json!({"a":true,"a@1.0.0":false}));
    let denied = p.0.rebuild(strict, &[]).unwrap();
    assert!(denied.scripts_run.is_empty());
    assert!(denied.unreviewed.is_empty());
    set_policy(json!({"a@1.0.0":true}));
    let ignored = ReifyOptions {
        ignore_scripts: true,
        ..strict
    };
    p.0.rebuild(ignored, &[]).unwrap();
    p.0.rebuild(strict, &["other".into()]).unwrap();
    assert!(!events.exists());
    let approved = p.0.rebuild(strict, &["a".into()]).unwrap();
    assert_eq!(approved.scripts_run.len(), 3);
    assert_eq!(
        fs::read_to_string(&events)
            .unwrap()
            .lines()
            .map(str::trim)
            .collect::<Vec<_>>(),
        ["pre", "install", "post"]
    );
    p.0.reify_with_options(strict, extract).unwrap();
    assert_eq!(
        fs::read_to_string(&events)
            .unwrap()
            .lines()
            .map(str::trim)
            .collect::<Vec<_>>(),
        ["pre", "install", "post"]
    );
    fs::remove_file(&events).unwrap();
    fs::remove_file(p.0.path.join("package-lock.json")).unwrap();
    let mut claimed = manifest;
    claimed["resolved"] = lock["packages"]["node_modules/a"]["resolved"].clone();
    fs::write(
        p.0.path.join("node_modules/a/package.json"),
        claimed.to_string(),
    )
    .unwrap();
    assert_eq!(
        p.0.rebuild(strict, &[]).unwrap_err().code,
        "ESTRICTALLOWSCRIPTS"
    );
    assert!(!events.exists());
}

#[test]
fn git_lock_requires_declared_origin_and_immutable_commit() {
    let p = Project::new("git-lock");
    for (request, url, valid) in [
        ("git+file:///fixture#main", "git+file:///fixture", true),
        ("git+file:///fixture#main", "git+file:///another", false),
        ("*", "git+file:///fixture", false),
        ("*", "git+https://example.invalid/some/repo.git", false),
        (
            "github:uNetworking/uWebSockets.js",
            "git+ssh://git@github.com/uNetworking/uWebSockets.js.git",
            true,
        ),
        (
            "github:some/repo",
            "git+ssh://git@github.com/some/other.git",
            false,
        ),
        (
            "github:some/repo",
            "git+ssh://other@github.com/some/repo.git",
            false,
        ),
        (
            "github:some/repo",
            "git+ssh://git@github.com:22/some/repo.git",
            false,
        ),
        (
            "github:some/repo",
            "git+ssh://git@github.com.invalid/some/repo.git",
            false,
        ),
        (
            "github:some/repo",
            "git+https://github.com/some/repo.git",
            true,
        ),
        (
            "github:some/repo",
            "git+https://github.com/some/other.git",
            false,
        ),
        (
            "git+file:///fixture#3333333333333333333333333333333333333333",
            "git+file:///fixture",
            false,
        ),
    ] {
        let root = json!({"dependencies":{"a":request}});
        fs::write(p.0.path.join("package.json"), root.to_string()).unwrap();
        let mut lock = json!({"lockfileVersion":3,"packages":{
            "":root,
            "node_modules/a":{"version":"1.0.0","resolved":format!("{url}#{}","a".repeat(40))}
        }});
        p.write(&lock);
        assert_eq!(p.0.frozen_tree().is_ok(), valid, "{request} => {url}");
        lock["packages"]["node_modules/a"]["resolved"] = json!(format!("{url}#main"));
        p.write(&lock);
        assert!(p.0.frozen_tree().is_err());
    }
}

#[test]
fn local_git_dependency_is_never_fetched_transitively() {
    let error = Arborist::build_ideal_tree(json!({"dependencies":{"a":"*"}}), |edge| {
        assert_eq!(edge.name, "a");
        Ok(json!({"name":"a","version":"1.0.0","dependencies":{"b":"git+file:///fixture"}}))
    })
    .unwrap_err();
    assert_eq!(error.code, "EINVALIDGIT");
}

#[test]
fn remote_tarball_requires_direct_declaration() {
    let url = "https://example.invalid/package.tgz";
    let root = json!({"dependencies":{"a":url}});
    let p = Project::new("remote");
    fs::write(p.0.path.join("package.json"), root.to_string()).unwrap();
    let mut lock = lockfile();
    lock["packages"][""] = root;
    lock["packages"]["node_modules/a"]["resolved"] = json!(url);
    p.write(&lock);
    assert!(p.0.frozen_tree().is_ok());
    lock["packages"]["node_modules/a"]["dependencies"] = json!({"b":url});
    lock["packages"]["node_modules/b"] =
        json!({"version":"2.0.0","resolved":url,"integrity":"sha512-fixture"});
    p.write(&lock);
    assert_eq!(p.0.frozen_tree().unwrap_err().code, "EALLOWREMOTE");
    let err = Arborist::build_ideal_tree(json!({"dependencies":{"a":"*"}}), |edge| {
        assert_eq!(edge.name, "a");
        Ok(json!({"name":"a","version":"1.0.0","dependencies":{"b":url}}))
    })
    .unwrap_err();
    assert_eq!(err.code, "EALLOWREMOTE");
}

// No-change branch of test/diff.js and test/arborist/reify.js.
#[test]
fn incremental_unchanged_tree_preserves_files_and_root_events_but_ci_is_clean() {
    let p = Project::new("incremental");
    let mut lock = lockfile();
    lock["packages"]["node_modules/a"]["resolved"] =
        json!("https://registry.example/a/-/a-1.0.0.tgz");
    lock["packages"]["node_modules/a"]["hasInstallScript"] = json!(true);
    p.write(&lock);
    fs::write(p.0.path.join("package.json"),json!({
        "dependencies":{"a":"^1"},"scripts":{"postinstall":"echo root >> events"},"allowScripts":{"a":true}
    }).to_string()).unwrap();
    let opts = modpkg_arborist::ReifyOptions {
        run_root_scripts: true,
        ..Default::default()
    };
    let extract = |_: &modpkg_arborist::Node, dest: &std::path::Path| {
        fs::write(
            dest.join("package.json"),
            json!({"name":"a","version":"1.0.0","scripts":{"install":"echo dependency >> events"}})
                .to_string(),
        )
        .unwrap();
        Ok(())
    };
    let (_, reused) =
        p.0.reify_incremental(p.0.load_virtual().unwrap(), opts, extract)
            .unwrap();
    assert!(!reused);
    let marker = p.0.path.join("node_modules/a/manual.txt");
    fs::write(&marker, "manual").unwrap();
    let (_, reused) =
        p.0.reify_incremental(p.0.load_virtual().unwrap(), opts, |_, _| {
            panic!("unchanged")
        })
        .unwrap();
    assert!(reused);
    assert_eq!(fs::read_to_string(&marker).unwrap(), "manual");
    assert_eq!(
        fs::read_to_string(p.0.path.join("events"))
            .unwrap()
            .lines()
            .count(),
        2
    );
    assert_eq!(
        fs::read_to_string(p.0.path.join("node_modules/a/events"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    p.0.reify_with_options(opts, extract).unwrap();
    assert!(!marker.exists());
    let pkg = p.0.path.join("node_modules/a/package.json");
    fs::write(&pkg, r#"{"name":"a","version":"0.0.1"}"#).unwrap();
    let (_, reused) =
        p.0.reify_incremental(p.0.load_virtual().unwrap(), opts, extract)
            .unwrap();
    assert!(!reused);
    let installed: Value = serde_json::from_slice(&fs::read(pkg).unwrap()).unwrap();
    assert_eq!(installed["version"], "1.0.0");
    lock["packages"]["node_modules/a"]["integrity"] = json!("sha512-changed");
    p.write(&lock);
    let (_, reused) =
        p.0.reify_incremental(p.0.load_virtual().unwrap(), opts, extract)
            .unwrap();
    assert!(!reused);
}

#[cfg(unix)]
#[test]
fn incremental_repairs_missing_bins_and_rejects_unsafe_links() {
    let p = Project::new("incremental-bins");
    let mut lock = lockfile();
    lock["packages"]["node_modules/a"]["bin"] = json!({"a":"a.js"});
    p.write(&lock);
    let extract = |_: &modpkg_arborist::Node, dest: &std::path::Path| {
        fs::write(
            dest.join("package.json"),
            json!({"name":"a","version":"1.0.0","bin":{"a":"a.js"}}).to_string(),
        )
        .unwrap();
        fs::write(dest.join("a.js"), "#!/usr/bin/env node\n").unwrap();
        Ok(())
    };
    let run = || {
        p.0.reify_incremental(p.0.load_virtual().unwrap(), Default::default(), extract)
            .unwrap()
            .1
    };
    assert!(!run());
    assert!(run());
    let modules = p.0.path.join("node_modules");
    let bin = modules.join(".bin/a");
    fs::remove_file(&bin).unwrap();
    assert!(!run());
    assert!(bin.is_file());
    fs::remove_file(&bin).unwrap();
    std::os::unix::fs::symlink("../../package.json", &bin).unwrap();
    assert!(!run());
    assert_eq!(
        bin.canonicalize().unwrap(),
        modules.join("a/a.js").canonicalize().unwrap()
    );
    fs::remove_dir_all(modules.join("a")).unwrap();
    std::os::unix::fs::symlink("..", modules.join("a")).unwrap();
    assert!(!run());
    assert!(!modules.join("a").is_symlink());
}

#[test]
fn legacy_peer_deps_applies_to_frozen_and_actual_trees() {
    let p = Project::new("legacy-peer");
    let mut lock = lockfile();
    lock["packages"]["node_modules/a"]["peerDependencies"] = json!({"missing":"*"});
    p.write(&lock);
    assert_eq!(p.0.frozen_tree().unwrap_err().code, "EUSAGE");
    let arb = Arborist::new(&p.0.path).with_legacy_peer_deps(true);
    arb.reify(|_, dest| {
        fs::write(
            dest.join("package.json"),
            json!({"name":"a","version":"1.0.0","peerDependencies":{"missing":"*"}}).to_string(),
        )
        .unwrap();
        Ok(())
    })
    .unwrap();
    for tree in [arb.load_virtual().unwrap(), arb.load_actual().unwrap()] {
        assert!(tree
            .inventory
            .get("node_modules/a")
            .unwrap()
            .edges_out
            .is_empty());
    }
    assert!(p
        .0
        .load_actual()
        .unwrap()
        .inventory
        .get("node_modules/a")
        .unwrap()
        .edges_out["missing"]
        .missing());
}

#[cfg(unix)]
#[test]
fn workspace_edit_is_in_memory_until_after_reify() {
    let p = Project::new("workspace-edit");
    let root = json!({"name":"project","workspaces":["packages/*"]});
    fs::write(p.0.path.join("package.json"), root.to_string()).unwrap();
    let path = p.0.path.join("packages/app");
    fs::create_dir_all(&path).unwrap();
    let manifest = path.join("package.json");
    let original = json!({"name":"app","version":"1.0.0"});
    fs::write(&manifest, original.to_string()).unwrap();
    let mut edited = original.clone();
    edited["dependencies"] = json!({"new-dep":"^1.0.0"});
    let build = || {
        Arborist::new(&p.0.path).with_workspace_manifest(&path,edited.clone()).unwrap()
        .build_ideal_tree_at(root.clone(),None,&["new-dep".into()],|edge|{
            assert_eq!(edge.from,"packages/app");
            assert_eq!(fs::read_to_string(&manifest).unwrap(),original.to_string());
            Ok(json!({"name":"new-dep","version":"1.0.0","integrity":"sha512-fixture","resolved":"https://registry.example/new-dep"}))
        }).unwrap()
    };
    let tree = build();
    let lock = tree.lockfile_v3().unwrap();
    assert_eq!(
        lock["packages"]["packages/app"]["dependencies"],
        edited["dependencies"]
    );
    assert!(lock["packages"][""]["dependencies"].is_null());
    assert!(p
        .0
        .reify_incremental(tree, Default::default(), |_, _| Err(Error::new(
            "EFETCH", "offline"
        )))
        .is_err());
    assert_eq!(fs::read_to_string(&manifest).unwrap(), original.to_string());
    p.assert_preserved();
    let (_, reused) =
        p.0.reify_incremental(build(), Default::default(), |node, dest| {
            assert_eq!(fs::read_to_string(&manifest).unwrap(), original.to_string());
            fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
            Ok(())
        })
        .unwrap();
    assert!(!reused);
    assert!(p.0.path.join("node_modules/new-dep/package.json").exists());
    assert_eq!(fs::read_to_string(&manifest).unwrap(), original.to_string());
    let stale = build();
    fs::write(&manifest, edited.to_string()).unwrap();
    let err =
        p.0.reify_incremental(stale, Default::default(), |_, _| panic!("stale workspace"))
            .unwrap_err();
    assert_eq!(err.code, "ESTALE");
    p.write(&lock);
    p.0.frozen_tree().unwrap();
}

#[test]
fn workspace_edit_rejects_undeclared_or_renamed_packages() {
    let p = Project::new("workspace-guard");
    let path = p.0.path.join("folder");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("package.json"), r#"{"name":"app"}"#).unwrap();
    let new = || Arborist::new(&p.0.path);
    assert_eq!(
        new()
            .with_workspace_manifest("folder", json!({"name":"other"}))
            .unwrap_err()
            .code,
        "EINVALIDPACKAGEDATA"
    );
    let arb = new()
        .with_workspace_manifest("folder", json!({"name":"app"}))
        .unwrap();
    assert_eq!(
        arb.build_ideal_tree_at(json!({}), None, &[], |_| panic!("no dependencies"))
            .unwrap_err()
            .code,
        "EWORKSPACES"
    );
}

#[cfg(unix)]
#[test]
fn workspace_bins_link_after_explicit_prepare_and_stay_in_package() {
    use std::os::unix::fs::symlink;
    let p = Project::new("workspace-bin");
    let root = json!({"workspaces":["packages/*"],"allowScripts":{"file:packages/app":true}});
    fs::write(p.0.path.join("package.json"), root.to_string()).unwrap();
    let dir = p.0.path.join("packages/app");
    fs::create_dir_all(&dir).unwrap();
    let pkg = json!({"name":"@scope/app","version":"1.0.0","bin":{"app":"app.js"},
        "scripts":{"prepare":"echo prepared > app.js"}});
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    let tree =
        p.0.build_ideal_tree_at(root, None, &[], |_| panic!("no registry"))
            .unwrap();
    let lock = tree.lockfile_v3().unwrap();
    p.write(&lock);
    p.0.reify_tree(tree, Default::default(), |_, _| panic!("no extraction"))
        .unwrap();
    let bin = p.0.path.join("node_modules/.bin/app");
    assert_eq!(fs::read_to_string(&bin).unwrap().trim(), "prepared");
    assert_eq!(
        bin.canonicalize().unwrap(),
        dir.join("app.js").canonicalize().unwrap()
    );
    p.0.reify(|_, _| panic!("no extraction")).unwrap();
    assert!(bin.is_file());
    fs::remove_file(dir.join("app.js")).unwrap();
    symlink("../../package.json", dir.join("app.js")).unwrap();
    assert_eq!(p.0.frozen_tree().unwrap_err().code, "EINVALIDLOCATION");
}

#[test]
fn bounded_extraction_joins_workers_before_rollback() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    let project = Project::new("parallel");
    let mut lock = lockfile();
    for name in ["b", "c", "d"] {
        lock["packages"][""]["dependencies"][name] = json!("^1");
        lock["packages"][format!("node_modules/{name}")] =
            lock["packages"]["node_modules/a"].clone();
    }
    fs::write(
        project.0.path.join("package.json"),
        lock["packages"][""].to_string(),
    )
    .unwrap();
    project.write(&lock);
    let live = AtomicUsize::new(0);
    let peak = AtomicUsize::new(0);
    let completed = AtomicUsize::new(0);
    let threads = std::sync::Mutex::new(std::collections::HashSet::new());
    let result = project
        .0
        .reify_parallel(None, Default::default(), 2, |node, path| {
            threads.lock().unwrap().insert(std::thread::current().id());
            peak.fetch_max(live.fetch_add(1, SeqCst) + 1, SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(5));
            fs::write(
                path.join("package.json"),
                json!({"name":node.name,"version":"1.0.0"}).to_string(),
            )
            .unwrap();
            live.fetch_sub(1, SeqCst);
            completed.fetch_add(1, SeqCst);
            if node.name == "c" {
                return Err(Error::new("EFETCH", "simulated"));
            }
            Ok(())
        });
    assert_eq!(result.unwrap_err().code, "EFETCH");
    assert_eq!(live.load(SeqCst), 0);
    assert!(peak.load(SeqCst) <= 2);
    assert_eq!(completed.load(SeqCst), 4);
    assert!(threads.into_inner().unwrap().len() <= 2);
    project.assert_preserved();
    assert!(!project
        .0
        .path
        .join(format!(".modpkg-stage-{}", std::process::id()))
        .exists());
}

// Local translations of test/patch.js and reify patch integrity cases.
#[test]
fn patched_registry_install_frozen_replay_and_failure_atomicity() {
    let p = Project::new("patched");
    let root = json!({"dependencies":{"a":"^1"},"patchedDependencies":{"a@1.0.0":"patch.diff"}});
    fs::write(p.0.path.join("package.json"), root.to_string()).unwrap();
    let patch = p.0.path.join("patch.diff");
    let changes = "--- a/index.js\n+++ b/index.js\n@@ -1,2 +1,2 @@\n first\n-before\n+after\n--- /dev/null\n+++ b/new/added.js\n@@ -0,0 +1 @@\n+created\n--- a/gone.js\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n";
    fs::write(&patch, changes).unwrap();
    let build = || {
        p.0.build_ideal_tree_at(root.clone(), None, &[], |_| {
            Ok(lockfile()["packages"]["node_modules/a"].clone())
        })
        .unwrap()
    };
    let tree = build();
    let lock = tree.lockfile().unwrap();
    assert_eq!(lock["lockfileVersion"], 4);
    assert_eq!(
        lock["packages"]["node_modules/a"]["patched"]["path"],
        "patch.diff"
    );
    assert!(lock["packages"]["node_modules/a"]["patched"]["integrity"]
        .as_str()
        .unwrap()
        .starts_with("sha512-"));
    assert_eq!(tree.lockfile_v3().unwrap_err().code, "ELOCKFILEVERSION");
    p.write(&lock);
    let extract = |_: &modpkg_arborist::Node, path: &std::path::Path| {
        fs::write(
            path.join("package.json"),
            r#"{"name":"a","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(path.join("index.js"), "first\nbefore\n").unwrap();
        fs::write(path.join("gone.js"), "gone\n").unwrap();
        Ok(())
    };
    p.0.reify_tree(tree, Default::default(), extract).unwrap();
    let frozen = p.0.reify(extract).unwrap();
    assert_eq!(frozen.hidden_lockfile().unwrap()["lockfileVersion"], 3);
    let dir = p.0.path.join("node_modules/a");
    assert_eq!(
        fs::read_to_string(dir.join("index.js")).unwrap(),
        "first\nafter\n"
    );
    assert_eq!(
        fs::read_to_string(dir.join("new/added.js")).unwrap(),
        "created\n"
    );
    assert!(!dir.join("gone.js").exists());
    fs::write(&patch, changes.replace("-before", "-invalid")).unwrap();
    assert_eq!(p.0.frozen_tree().unwrap_err().code, "EPATCHINTEGRITY");
    assert_eq!(
        p.0.reify_tree(build(), Default::default(), extract)
            .unwrap_err()
            .code,
        "EPATCHFAILED"
    );
    assert_eq!(
        fs::read_to_string(dir.join("index.js")).unwrap(),
        "first\nafter\n"
    );
    fs::write(&patch, changes.replace("b/new/added.js", "b/../../outside")).unwrap();
    assert_eq!(
        p.0.reify_tree(build(), Default::default(), extract)
            .unwrap_err()
            .code,
        "EPATCHUNSAFE"
    );
    assert!(!p.0.path.join("outside").exists());
    let prior = p.0.load_virtual().unwrap();
    let clean =
        p.0.build_ideal_tree_at(
            json!({"dependencies":{"a":"^1"}}),
            Some(&prior),
            &[],
            |_| panic!("pinned"),
        )
        .unwrap();
    assert!(clean.lockfile().unwrap()["packages"]["node_modules/a"]["patched"].is_null());
}

#[test]
fn patch_selector_and_source_errors() {
    let p = Project::new("patch-errors");
    for (settings, code) in [
        (json!({"b":"unused.patch"}), "EPATCHUNUSED"),
        (json!({"a":"file.patch"}), "EPATCHNOTFOUND"),
        (json!({"a":"../other.patch"}), "EPATCHUNSAFE"),
        (
            json!({"a@>=1":"one.patch","a@<2":"two.patch"}),
            "EPATCHAMBIGUOUS",
        ),
    ] {
        let root = json!({"dependencies":{"a":"^1"},"patchedDependencies":settings});
        let err =
            p.0.build_ideal_tree_at(root, None, &[], |_| {
                Ok(lockfile()["packages"]["node_modules/a"].clone())
            })
            .unwrap_err();
        assert_eq!(err.code, code);
        p.assert_preserved();
    }
}

#[test]
fn npm_omits_empty_dependency_maps_from_the_lock() {
    let project = Project::new("empty-declarations");
    project.write(&lockfile());
    project.0.reify(|_,dest|{
        fs::write(dest.join("package.json"),r#"{"name":"a","version":"1.0.0","peerDependencies":{},"dependencies":{},"optionalDependencies":{},"peerDependenciesMeta":{}}"#).unwrap();
        Ok(())
    }).unwrap();
}

// Ported from npm/cli Arborist "a workspace with a conflicted nested duplicated dep".
#[cfg(unix)]
#[test]
fn workspace_nested_conflict_replay_and_directory_rollback() {
    let p = Project::new("workspace-conflict");
    let base = &p.0.path;
    let root = json!({"name":"app","workspaces":["packages/*"],"scripts":{"postinstall":"test -f packages/b/node_modules/x/package.json && echo reached > reached; exit 7"}});
    fs::write(base.join("package.json"), root.to_string()).unwrap();
    for (member, version) in [("a", "1"), ("b", "2")] {
        let path = base.join("packages").join(member);
        fs::create_dir_all(path.join("node_modules")).unwrap();
        fs::write(path.join("node_modules/previous"), member).unwrap();
        fs::write(
            path.join("package.json"),
            json!({"name":member,"version":"1.0.0","dependencies":{"x":version}}).to_string(),
        )
        .unwrap();
    }
    let extract = |node: &modpkg_arborist::Node, dest: &std::path::Path| {
        fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
        Ok(())
    };
    let tree=p.0.build_ideal_tree_at(root.clone(),None,&[],|edge|{
        assert_eq!(edge.name,"x");
        Ok(json!({"name":"x","version":format!("{}.0.0",edge.spec),"integrity":"sha512-fixture","resolved":format!("https://registry.example/x-{}.tgz",edge.spec)}))
    }).unwrap();
    let lock = tree.lockfile_v3().unwrap();
    assert_eq!(lock["packages"]["node_modules/x"]["version"], "1.0.0");
    assert_eq!(
        lock["packages"]["packages/b/node_modules/x"]["version"],
        "2.0.0"
    );
    p.write(&lock);
    let replay = p.0.load_virtual().unwrap();
    let reused =
        p.0.build_ideal_tree_at(root, Some(&replay), &[], |_| {
            panic!("should reuse workspace locks")
        })
        .unwrap();
    assert_eq!(reused.lockfile_v3().unwrap(), lock);
    let fail =
        p.0.reify_tree(
            tree,
            modpkg_arborist::ReifyOptions {
                run_root_scripts: true,
                ..Default::default()
            },
            extract,
        )
        .unwrap_err();
    assert_eq!(fail.code, "ELIFECYCLE");
    assert!(
        base.join("reached").exists(),
        "root lifecycle saw nested modules"
    );
    p.assert_preserved();
    for member in ["a", "b"] {
        assert_eq!(
            fs::read_to_string(
                base.join("packages")
                    .join(member)
                    .join("node_modules/previous")
            )
            .unwrap(),
            member
        );
    }
    p.0.reify(extract).unwrap();
    assert!(!base.join("packages/a/node_modules/previous").exists());
    let installed = p.0.load_actual().unwrap();
    for (loc, expected) in [
        ("packages/a", "node_modules/x"),
        ("packages/b", "packages/b/node_modules/x"),
    ] {
        assert_eq!(
            installed.inventory.get(loc).unwrap().edges_out["x"]
                .to
                .as_deref(),
            Some(expected)
        );
    }
    let hidden: Value =
        serde_json::from_slice(&fs::read(base.join("node_modules/.package-lock.json")).unwrap())
            .unwrap();
    assert_eq!(
        hidden["packages"]["packages/b/node_modules/x"]["version"],
        "2.0.0"
    );
}

#[cfg(unix)]
#[test]
fn nested_workspace_rejects_redirected_node_modules_before_extraction() {
    let p = Project::new("workspace-redirect");
    let workspace = p.0.path.join("packages/app");
    fs::create_dir_all(&workspace).unwrap();
    let root = json!({"name":"root","workspaces":["packages/*"]});
    fs::write(p.0.path.join("package.json"), root.to_string()).unwrap();
    fs::write(
        workspace.join("package.json"),
        r#"{"name":"app","version":"1.0.0"}"#,
    )
    .unwrap();
    let tree =
        p.0.build_ideal_tree_at(root, None, &[], |_| panic!())
            .unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("keep"), "untouched").unwrap();
    std::os::unix::fs::symlink(outside.path(), workspace.join("node_modules")).unwrap();
    let err =
        p.0.reify_tree(tree, Default::default(), |_, _| panic!())
            .unwrap_err();
    assert_eq!(err.code, "EINVALIDLOCATION");
    assert_eq!(
        fs::read_to_string(outside.path().join("keep")).unwrap(),
        "untouched"
    );
    p.assert_preserved();
}

#[test]
fn malformed_lock_entries_do_not_reach_extraction_or_disappear_during_install() {
    let p = Project::new("invalid-lock-shapes");
    for bad in [
        Value::Null,
        json!({"optional":true}),
        json!({"version":"latest"}),
        json!({"version":1}),
        json!({"version":"1.0.0","integrity":{}}),
        json!({"version":"1.0.0","link":"false"}),
        json!({"version":"1.0.0","peer":"true"}),
        json!({"version":"1.0.0","dependencies":{"b":true}}),
        json!({"version":"1.0.0","dependencies":[]}),
    ] {
        let mut lock = lockfile();
        lock["packages"]["node_modules/a"] = bad.clone();
        p.write(&lock);
        let err =
            p.0.reify(|_, _| panic!("malformed lock must not extract"))
                .unwrap_err();
        assert_eq!(err.code, "EINVALIDLOCK", "{bad:?}");
        assert_eq!(
            p.0.load_virtual_for_install().unwrap_err().code,
            "EINVALIDLOCK"
        );
        p.assert_preserved();
    }
}

#[test]
fn wildcard_dependencies_require_a_concrete_lock_version() {
    let p = Project::new("wildcard-invalid-lock");
    let mut lock = lockfile();
    lock["packages"][""]["dependencies"]["a"] = "*".into();
    fs::write(
        p.0.path.join("package.json"),
        lock["packages"][""].to_string(),
    )
    .unwrap();
    lock["packages"]["node_modules/a"]["version"] = "not-a-version".into();
    p.write(&lock);
    assert_eq!(p.0.frozen_tree().unwrap_err().code, "EINVALIDLOCK");
    p.assert_preserved();
}

// npm/cli's own lock has registry dependencies with version and dependency
// declarations but neither resolved nor integrity. Keep the trusted identity.
#[test]
fn sparse_registry_entries_keep_identity_and_lock_bytes() {
    for (name, spec) in [("a", "^1"), ("@scope/target", "npm:@scope/target@^1")] {
        let p = Project::new("sparse-lock");
        let root = json!({"dependencies":{"a":spec}});
        fs::write(p.0.path.join("package.json"), root.to_string()).unwrap();
        let lock = json!({"lockfileVersion":3,"packages":{"":root,
            "node_modules/a":{"name":name,"version":"1.0.0","dependencies":{"b":"2"}},
            "node_modules/a/node_modules/b":{"version":"2.0.0"}
        }});
        p.write(&lock);
        let previous = fs::read(p.0.path.join("package-lock.json")).unwrap();
        let mut fetched = Vec::new();
        p.0.reify(|node, dest| {
            assert_eq!(node.registry_names, [node.package_name()]);
            fetched.push(node.package_name().to_owned());
            fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
            Ok(())
        })
        .unwrap();
        assert_eq!(fetched, [name, "b"]);
        assert_eq!(
            fs::read(p.0.path.join("package-lock.json")).unwrap(),
            previous
        );
    }
}

#[test]
fn sparse_registry_entries_never_fill_partial_or_untrusted_records() {
    let p = Project::new("sparse-lock-invalid");
    for meta in [
        json!({"version":"1.0.0","resolved":"https://registry.example/a"}),
        json!({"version":"1.0.0","integrity":"sha512-fixture"}),
        json!({"version":"1.0.0","name":"other"}),
        json!({"version":"1.0.0","integrity":null,"resolved":null}),
        json!({"version":"1.0.0","resolved":"ftp://example/a","integrity":"sha512-fixture"}),
    ] {
        let mut lock = lockfile();
        lock["packages"]["node_modules/a"] = meta;
        p.write(&lock);
        assert!(p
            .0
            .reify(|_, _| panic!("No registry fallback for malformed metadata"))
            .is_err());
        p.assert_preserved();
    }
}

#[test]
fn project_bundle_members_are_still_extracted_from_the_registry() {
    let p = Project::new("project-bundle");
    let root = json!({"dependencies":{"a":"^1"},"bundleDependencies":["a"]});
    fs::write(p.0.path.join("package.json"), root.to_string()).unwrap();
    let lock = json!({"lockfileVersion":3,"packages":{"":root,
        "node_modules/a":{"version":"1.0.0","inBundle":true,"dependencies":{"b":"^2"}},
        "node_modules/b":{"version":"2.0.0","inBundle":true,"resolved":"https://registry.example/b","integrity":"sha512-fixture"}
    }});
    p.write(&lock);
    let mut fetched = Vec::new();
    p.0.reify(|node, dest| {
        fetched.push(node.name.clone());
        fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
        Ok(())
    })
    .unwrap();
    assert_eq!(fetched, ["a", "b"]);
}

#[test]
fn extraction_panic_fails_the_install_without_replacing_modules() {
    let project = Project::new("thread-failure");
    let mut lock = lockfile();
    lock["packages"][""]["dependencies"]["b"] = json!("^1");
    lock["packages"]["node_modules/b"] = lock["packages"]["node_modules/a"].clone();
    fs::write(
        project.0.path.join("package.json"),
        lock["packages"][""].to_string(),
    )
    .unwrap();
    project.write(&lock);
    let completed = std::sync::atomic::AtomicBool::new(false);
    let result = project
        .0
        .reify_parallel(None, Default::default(), 2, |node, path| {
            if node.name == "a" {
                panic!("simulated extractor panic");
            }
            fs::write(
                path.join("package.json"),
                r#"{"name":"b","version":"1.0.0"}"#,
            )
            .unwrap();
            completed.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        });
    assert_eq!(result.unwrap_err().code, "EIO");
    assert!(completed.load(std::sync::atomic::Ordering::SeqCst));
    project.assert_preserved();
}

#[test]
fn frozen_optional_edges_override_duplicate_production_entries() {
    let p = Project::new("optional-duplicate");
    let mut lock = lockfile();
    lock["packages"][""]["optionalDependencies"] = json!({"a":"^1"});
    lock["packages"]["node_modules/a"]["optional"] = json!(true);
    p.write(&lock);
    fs::write(
        p.0.path.join("package.json"),
        r#"{"optionalDependencies":{"a":"^1"}}"#,
    )
    .unwrap();
    let tree = p.0.frozen_tree().unwrap();
    assert_eq!(
        tree.root().unwrap().edges_out["a"].kind,
        modpkg_arborist::EdgeType::Optional
    );
    lock["packages"][""]["dependencies"]["b"] = json!("1");
    p.write(&lock);
    assert_eq!(p.0.frozen_tree().unwrap_err().code, "EUSAGE");
}

#[test]
fn frozen_tree_repairs_only_invalid_shadowing_copies() {
    let p = Project::new("stale-nested");
    let mut lock = lockfile();
    let nested = "node_modules/a/node_modules/b";
    let packages = &mut lock["packages"];
    packages["node_modules/a"]["optionalDependencies"] = json!({"b":"2.0.0"});
    packages[""]["optionalDependencies"] = json!({"b":"*"});
    fs::write(p.0.path.join("package.json"), packages[""].to_string()).unwrap();
    for key in ["node_modules/b", nested] {
        packages[key] = json!({"version":"2.0.0","optional":true,"integrity":"sha512-fixture","resolved":"https://registry.example/b"});
    }
    p.write(&lock);
    assert!(p.0.frozen_tree().unwrap().inventory.get(nested).is_some());
    lock["packages"][nested]["version"] = json!("1.0.0");
    p.write(&lock);
    assert!(p.0.frozen_tree().unwrap().inventory.get(nested).is_none());
    lock["packages"]["node_modules/b"]["version"] = json!("1.0.0");
    p.write(&lock);
    assert_eq!(p.0.frozen_tree().unwrap_err().code, "EUSAGE");
}

#[test]
fn frozen_tree_discards_marked_orphans_but_still_checks_paths() {
    let p = Project::new("orphan");
    let mut lock = lockfile();
    let location = "node_modules/removed/node_modules/leftover";
    lock["packages"][location] = json!({"version":"1.0.0","extraneous":true});
    p.write(&lock);
    let tree = p.0.frozen_tree().unwrap();
    assert_eq!(tree.inventory.iter().len(), 2);
    assert_eq!(
        tree.hidden_lockfile().unwrap()["packages"][location],
        lock["packages"][location]
    );
    lock["packages"]["node_modules/removed/node_modules/.."] = json!({"extraneous":true});
    p.write(&lock);
    assert_eq!(p.0.frozen_tree().unwrap_err().code, "EINVALIDLOCATION");
}

// npm/cli test/fixtures/allow-scripts-orphan.js and test/lib/commands/ci.js.
#[test]
fn strict_ci_skips_orphan_under_local_package() {
    for workspace in [true, false] {
        for deny in [true, false] {
            let p = Project::new("workspace-orphan");
            let mut pkg = json!({"name":"root","version":"1.0.0"});
            if workspace {
                pkg["workspaces"] = json!(["app"])
            } else {
                pkg["dependencies"] = json!({"app":"file:app"})
            }
            let app = json!({"name":"app","version":"1.0.0","dependencies":{"abbrev":"1.0.0"}});
            fs::create_dir(p.0.path.join("app")).unwrap();
            fs::write(p.0.path.join("app/package.json"), app.to_string()).unwrap();
            let orphan = "app/node_modules/abbrev/node_modules/orphan";
            let mut lock = json!({"lockfileVersion":3,"packages":{"":pkg,"app":app,"node_modules/app":{"link":true,"resolved":"app"},"node_modules/abbrev":{"version":"1.0.0","resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.0.0.tgz","integrity":"sha512-fixture"},(orphan):{"version":"1.0.0","resolved":"https://registry.npmjs.org/orphan/-/orphan-1.0.0.tgz","hasInstallScript":true,"extraneous":true}}});
            if deny {
                pkg["allowScripts"] = json!({"orphan":false});
            }
            fs::write(p.0.path.join("package.json"), pkg.to_string()).unwrap();
            p.write(&lock);
            let mut opts = modpkg_arborist::ReifyOptions::default();
            for strict in [false, true] {
                opts.strict_allow_scripts = strict;
                let tree = p.0.frozen_tree_with_options(opts).unwrap();
                assert!(tree.inventory.get("node_modules/abbrev").is_some());
                assert!(tree.inventory.get(orphan).is_none());
            }
            lock["packages"]["node_modules/abbrev"]["hasInstallScript"] = json!(true);
            p.write(&lock);
            let error = p.0.frozen_tree_with_options(opts).unwrap_err();
            assert_eq!(error.code, "ESTRICTALLOWSCRIPTS");
            assert!(error.message.contains("1 package(s) have install scripts not covered by allowScripts:\n  abbrev@1.0.0"),"{error}");
            p.assert_preserved();
        }
    }
}

// npm ci can use a hoisted dependency already reachable in the original lock,
// even when the project no longer needs the old parent or its other children.
fn promoted_lock() -> Value {
    let mut lock = lockfile();
    lock["packages"][""]["dependencies"] = json!({"parent":"1.0.0"});
    lock["packages"]["node_modules/parent"] = json!({
        "version":"1.0.0","resolved":"https://registry.example/parent","integrity":"sha512-fixture",
        "dependencies":{"a":"1.0.0","other":"1.0.0"}
    });
    lock["packages"]["node_modules/other"] = json!({
        "version":"1.0.0","resolved":"https://registry.example/other","integrity":"sha512-fixture"
    });
    lock
}

#[test]
fn frozen_promoted_dependency_prunes_old_parents_without_lock_writes() {
    let p = Project::new("promoted");
    let lock = promoted_lock();
    p.write(&lock);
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
    assert_eq!(
        fs::read_to_string(p.0.path.join("package-lock.json")).unwrap(),
        lock.to_string()
    );
    let hidden: Value = serde_json::from_slice(
        &fs::read(p.0.path.join("node_modules/.package-lock.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        hidden["packages"],
        json!({"node_modules/a":lock["packages"]["node_modules/a"]})
    );
    for name in ["parent", "other"] {
        assert!(!p.0.path.join("node_modules").join(name).exists());
    }
}

#[test]
fn frozen_promoted_dependency_requires_reachable_registry_identity_and_range() {
    for case in ["unreachable", "unsatisfied", "alias", "nested"] {
        let p = Project::new(case);
        let mut lock = promoted_lock();
        let packages = &mut lock["packages"];
        let deps = &mut packages["node_modules/parent"]["dependencies"];
        match case {
            "unreachable" => {
                deps.as_object_mut().unwrap().remove("a");
            }
            "unsatisfied" => {
                deps["a"] = json!("2.0.0");
                packages["node_modules/a"]["version"] = json!("2.0.0");
            }
            "alias" => {
                deps["a"] = json!("npm:other@1");
                packages["node_modules/a"]["name"] = json!("other");
            }
            "nested" => {
                let a = packages
                    .as_object_mut()
                    .unwrap()
                    .remove("node_modules/a")
                    .unwrap();
                packages["node_modules/parent/node_modules/a"] = a;
            }
            _ => unreachable!(),
        }
        p.write(&lock);
        let error =
            p.0.reify(|_, _| panic!("unexpected extraction for {case}"))
                .unwrap_err();
        assert_eq!(error.code, "EUSAGE", "{case}");
        p.assert_preserved();
        assert_eq!(
            fs::read_to_string(p.0.path.join("package-lock.json")).unwrap(),
            lock.to_string()
        );
    }
}

#[test]
fn frozen_promoted_dependency_ignores_detached_orphan_and_removed_scripts() {
    let p = Project::new("promoted-orphan");
    let mut lock = promoted_lock();
    lock["packages"]["node_modules/parent"]["hasInstallScript"] = json!(true);
    lock["packages"]["node_modules/gone/node_modules/orphan"] = json!({
        "version":"1.0.0","extraneous":true,"hasInstallScript":true
    });
    p.write(&lock);
    let tree =
        p.0.frozen_tree_with_options(modpkg_arborist::ReifyOptions {
            strict_allow_scripts: true,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(tree.inventory.iter().len(), 2);
    assert!(tree.inventory.get("node_modules/a").is_some());
    p.assert_preserved();
}

#[test]
fn frozen_promoted_dependency_becomes_required_from_dev_only_root() {
    let p = Project::new("promoted-dev");
    let mut lock = promoted_lock();
    lock["packages"][""] = json!({"devDependencies":{"parent":"1.0.0"}});
    for name in ["parent", "a", "other"] {
        lock["packages"][format!("node_modules/{name}")]["dev"] = json!(true);
    }
    p.write(&lock);
    let mut pkg = lock["packages"][""].clone();
    pkg["dependencies"] = json!({"a":"^1"});
    fs::write(p.0.path.join("package.json"), pkg.to_string()).unwrap();
    let tree = p.0.frozen_tree().unwrap();
    let flags = tree.calc_dep_flags(Default::default());
    assert!(!flags["node_modules/a"].dev);
    assert!(flags["node_modules/parent"].dev);
    assert!(flags["node_modules/other"].dev);
    assert_eq!(
        fs::read_to_string(p.0.path.join("package-lock.json")).unwrap(),
        lock.to_string()
    );
}

// Both production tools share a hoisted package. Only "other" needs helper.
fn frozen_root_edit(manifest: Value) -> (Project, Value) {
    let p = Project::new("root-edit");
    let mut lock = promoted_lock();
    let packages = &mut lock["packages"];
    packages[""]["dependencies"] = json!({"parent":"1.0.0","other":"1.0.0"});
    packages["node_modules/parent"]["dependencies"] = json!({"a":"1.0.0"});
    packages["node_modules/other"]["dependencies"] = json!({"a":"1.0.0","helper":"1.0.0"});
    packages["node_modules/helper"] = json!({
        "version":"1.0.0","resolved":"https://registry.example/helper","integrity":"sha512-fixture"
    });
    p.write(&lock);
    fs::write(p.0.path.join("package.json"), manifest.to_string()).unwrap();
    (p, lock)
}

fn assert_frozen_root_edit(manifest: Value, prod: &[&str], dev: &[&str]) {
    let (p, lock) = frozen_root_edit(manifest);
    let tree =
        p.0.reify(|node, dest| {
            let mut pkg = node.package.clone();
            pkg["name"] = json!(node.name);
            fs::write(dest.join("package.json"), pkg.to_string()).unwrap();
            Ok(())
        })
        .unwrap();
    let flags = tree.calc_dep_flags(Default::default());
    let hidden: Value = serde_json::from_slice(
        &fs::read(p.0.path.join("node_modules/.package-lock.json")).unwrap(),
    )
    .unwrap();
    let mut expected = json!({});
    for name in ["parent", "other", "a", "helper"] {
        let location = format!("node_modules/{name}");
        let present = prod.contains(&name) || dev.contains(&name);
        assert_eq!(tree.inventory.get(&location).is_some(), present, "{name}");
        assert_eq!(
            p.0.path.join(&location).join("package.json").exists(),
            present,
            "{name}"
        );
        if present {
            assert_eq!(flags[location.as_str()].dev, dev.contains(&name), "{name}");
            expected[&location] = lock["packages"][&location].clone();
            if dev.contains(&name) {
                expected[&location]["dev"] = json!(true);
            }
        }
    }
    assert_eq!(hidden["packages"], expected);
    assert_eq!(
        fs::read_to_string(p.0.path.join("package-lock.json")).unwrap(),
        lock.to_string()
    );
}

#[test]
fn frozen_root_edit_removes_one_parent_but_keeps_shared_child() {
    assert_frozen_root_edit(
        json!({"dependencies":{"parent":"1.0.0"}}),
        &["parent", "a"],
        &[],
    );
}

#[test]
fn frozen_root_edit_accepts_satisfied_parent_range_and_promoted_child() {
    assert_frozen_root_edit(
        json!({"dependencies":{"parent":"^1.0.0","a":"1.0.0"}}),
        &["parent", "a"],
        &[],
    );
}

#[test]
fn frozen_root_edit_moves_parent_to_dev_and_promotes_shared_child() {
    assert_frozen_root_edit(
        json!({"dependencies":{"a":"1.0.0"},"devDependencies":{"other":"1.0.0"}}),
        &["a"],
        &["other", "helper"],
    );
}

#[test]
fn frozen_root_edit_rejects_unsatisfied_parent_range_before_extraction() {
    let (p, lock) = frozen_root_edit(json!({"dependencies":{"parent":"^2.0.0","a":"1.0.0"}}));
    let error =
        p.0.reify(|_, _| panic!("unexpected extraction"))
            .unwrap_err();
    assert_eq!(error.code, "EUSAGE");
    p.assert_preserved();
    assert_eq!(
        fs::read_to_string(p.0.path.join("package-lock.json")).unwrap(),
        lock.to_string()
    );
}

// npm/cli workspaces/arborist/test/arborist/reify.js:1333. Check the exact
// source seen by the extraction callback, then the persisted hidden lock.
#[test]
fn scoped_registries() {
    let root = tempfile::tempdir().unwrap();
    let name = "@ruyadorno/theoretically-private-pkg";
    let location = format!("node_modules/{name}");
    let resolved =
        format!("https://npm.pkg.github.com/{name}/-/theoretically-private-pkg-1.2.3.tgz");
    let host = json!({"dependencies":{(name):"1.2.3"}});
    let package = json!({"name":name,"version":"1.2.3"});
    let lock = json!({"lockfileVersion":3,"packages":{
        "":host,(location.clone()):{
            "version":"1.2.3","resolved":resolved,"integrity":"sha512-fixture"
        }
    }});
    fs::write(root.path().join("package.json"), host.to_string()).unwrap();
    let public = root.path().join("package-lock.json");
    fs::write(&public, lock.to_string()).unwrap();
    let mut calls = 0;
    let tree = Arborist::new(root.path())
        .reify(|node, dest| {
            calls += 1;
            assert_eq!(node.name, name);
            assert_eq!(node.package["resolved"], resolved);
            fs::write(dest.join("package.json"), package.to_string()).unwrap();
            Ok(())
        })
        .unwrap();
    assert_eq!(calls, 1);
    let hidden = tree.hidden_lockfile().unwrap();
    assert_eq!(hidden["packages"][&location]["resolved"], resolved);
    let data = fs::read(root.path().join("node_modules/.package-lock.json")).unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&data).unwrap(), hidden);
    assert_eq!(fs::read_to_string(public).unwrap(), lock.to_string());
}

#[test]
fn root_metadata_change_refreshes_only_the_hidden_header() {
    let p = Project::new("header");
    let mut lock = lockfile();
    let update = |lock: &mut Value, name: &str, version: &str| {
        lock["name"] = json!(name);
        lock["version"] = json!(version);
        lock["packages"][""]["name"] = json!(name);
        lock["packages"][""]["version"] = json!(version);
        fs::write(
            p.0.path.join("package.json"),
            lock["packages"][""].to_string(),
        )
        .unwrap();
        p.write(lock);
    };
    update(&mut lock, "old", "1.0.0");
    let opts = modpkg_arborist::ReifyOptions {
        ignore_scripts: true,
        ..Default::default()
    };
    p.0.reify_incremental(p.0.load_virtual().unwrap(), opts, |_, dest| {
        fs::write(
            dest.join("package.json"),
            r#"{"name":"a","version":"1.0.0"}"#,
        )
        .unwrap();
        Ok(())
    })
    .unwrap();

    let hidden = p.0.path.join("node_modules/.package-lock.json");
    let saved = p.0.path.join("saved-lock");
    fs::hard_link(&hidden, &saved).unwrap();
    let old = fs::read(&hidden).unwrap();
    let before: Value = serde_json::from_slice(&old).unwrap();
    assert_eq!(before["version"], "1.0.0");
    update(&mut lock, "new", "1.1.0");
    let (_, reused) =
        p.0.reify_incremental(p.0.load_virtual().unwrap(), opts, |_, _| {
            panic!("root metadata changes do not affect installed dependencies")
        })
        .unwrap();
    assert!(reused);
    assert_eq!(fs::read(&saved).unwrap(), old);
    let after: Value = serde_json::from_slice(&fs::read(&hidden).unwrap()).unwrap();
    assert_eq!(after["name"], "new");
    assert_eq!(after["version"], "1.1.0");
    assert_eq!(after["packages"], before["packages"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |file: &std::path::Path| file.metadata().unwrap().permissions().mode();
        assert_eq!(mode(&hidden), mode(&saved));
    }
}
