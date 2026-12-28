//! Global and shallow cases from npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js.
//! The manifests retain the dependency specifications in npm's pinned registry mocks.
#[path = "support/isolated_registry.rs"]
mod isolated_registry;
use isolated_registry::{Registry, write_package};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn modules(root: &Path) -> PathBuf {
    let prefix = root.join("prefix");
    let base = if cfg!(windows) {
        prefix
    } else {
        prefix.join("lib")
    };
    base.join("node_modules")
}
fn run(root: &Path, packages: &Value, args: &[&str], global: bool) -> Output {
    invoke(root, packages, args, global, None)
}

fn invoke(
    root: &Path,
    packages: &Value,
    args: &[&str],
    global: bool,
    oracle: Option<&Path>,
) -> Output {
    let graph = if packages.is_array() {
        json!({"registry":packages})
    } else {
        packages.clone()
    };
    let registry = Registry::start(&graph, false);
    let mut cmd = match oracle {
        Some(script) => {
            let mut node = Command::new("node");
            node.arg(script);
            node
        }
        None => Command::new(env!("CARGO_BIN_EXE_mod")),
    };
    for (key, _) in std::env::vars_os() {
        let key_name = key.to_string_lossy().to_ascii_lowercase();
        if key_name.starts_with("npm_") || key_name.ends_with("_proxy") {
            cmd.env_remove(key);
        }
    }
    cmd.current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("NO_PROXY", "*")
        .args(args)
        .args([
            "--no-audit",
            "--no-fund",
            "--fetch-retries=0",
            "--registry",
            &registry.url,
            "--cache",
        ])
        .arg(root.join("cache"));
    if !args.contains(&"--ignore-scripts=false") {
        cmd.arg("--ignore-scripts");
    }
    if global {
        cmd.args(["--global", "--prefix"]).arg(root.join("prefix"));
    } else {
        cmd.arg("--install-strategy=shallow");
    }
    cmd.output().unwrap()
}
fn version(dir: &Path) -> Value {
    let pkg: Value = serde_json::from_slice(&fs::read(dir.join("package.json")).unwrap()).unwrap();
    pkg["version"].clone()
}

fn rimraf(global: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let registry = json!([
    {"name":"balanced-match","version":"1.0.0"},
    {"name":"brace-expansion","version":"1.1.11","dependencies":{"balanced-match":"^1.0.0","concat-map":"0.0.1"}},
    {"name":"concat-map","version":"0.0.1"},
    {"name":"fs.realpath","version":"1.0.0"},
    {"name":"glob","version":"7.1.6","dependencies":{"fs.realpath":"^1.0.0","inflight":"^1.0.4","inherits":"2","minimatch":"^3.0.4","once":"^1.3.0","path-is-absolute":"^1.0.0"}},
    {"name":"inflight","version":"1.0.6","dependencies":{"once":"^1.3.0","wrappy":"1"}},
    {"name":"inherits","version":"2.0.4"},
    {"name":"minimatch","version":"3.0.4","dependencies":{"brace-expansion":"^1.1.7"}},
    {"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}},
    {"name":"path-is-absolute","version":"1.0.1"},
    {"name":"wrappy","version":"1.0.2"},
    {"name":"rimraf","version":"3.0.2","dependencies":{"glob":"^7.1.3"}}
    ]);
    let out = run(root, &registry, &["install", "rimraf"], global);
    assert!(out.status.success(), "{out:?}");
    let nm = if global {
        modules(root)
    } else {
        root.join("node_modules")
    };
    for pkg in registry.as_array().unwrap() {
        let name = pkg["name"].as_str().unwrap();
        let path = if name == "rimraf" {
            nm.join(name)
        } else {
            assert!(!nm.join(name).exists());
            let path = nm.join("rimraf/node_modules").join(name);
            assert!(!path.join("node_modules").exists());
            path
        };
        assert_eq!(version(&path), pkg["version"], "{name}");
    }
}
#[test]
fn global_style() {
    rimraf(false);
}
#[test]
fn global() {
    rimraf(true);
}

#[test]
fn empty_global_request() {
    let tmp = tempfile::tempdir().unwrap();
    let out = run(tmp.path(), &json!([]), &["install"], true);
    assert!(!out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("code ENOENT"), "{stderr}");
    assert!(stderr.contains("syscall open"), "{stderr}");
    assert!(stderr.contains("package.json"), "{stderr}");
    #[cfg(unix)]
    assert_eq!(out.status.code(), Some(254));
    assert!(!modules(tmp.path()).exists());
}

#[test]
fn invalid_global_package_name() {
    // test/lib/commands/install.js passes a single empty operand.
    let tmp = tempfile::tempdir().unwrap();
    let out = run(tmp.path(), &json!([]), &["install", ""], true);
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("EUSAGE"),
        "{out:?}"
    );
}

#[test]
fn update_empty_global() {
    for create in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let nm = modules(root);
        if create {
            fs::create_dir_all(&nm).unwrap();
        }
        let out = run(root, &json!([]), &["update"], true);
        assert!(out.status.success(), "{out:?}");
        if nm.exists() {
            assert!(fs::read_dir(nm).unwrap().next().is_none());
        }
    }
}

#[test]
fn update_global_single() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = modules(root).join("abbrev");
    write_package(&path, &json!({"name":"abbrev","version":"1.0.0"}));
    let out = run(
        root,
        &json!([{"name":"abbrev","version":"1.1.1"}]),
        &["update"],
        true,
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(version(&path), "1.1.1");
}
#[test]
fn update_skips_hidden_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let nm = modules(root);
    let hidden = [
        ".hidden-non-package/node_modules",
        "@scope/.retired-package/node_modules",
    ];
    for path in hidden {
        fs::create_dir_all(nm.join(path)).unwrap();
    }
    let once = nm.join("once");
    let wrappy = once.join("node_modules/wrappy");
    write_package(
        &once,
        &json!({"name":"once","version":"1.3.1","dependencies":{"wrappy":"1"}}),
    );
    write_package(&wrappy, &json!({"name":"wrappy","version":"1.0.1"}));
    let registry = json!([{"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}},{"name":"wrappy","version":"1.0.2"}]);
    let out = run(root, &registry, &["update"], true);
    assert!(out.status.success(), "{out:?}");
    for path in hidden {
        assert!(nm.join(path).is_dir());
    }
    assert_eq!(version(&once), "1.4.0");
    assert_eq!(version(&wrappy), "1.0.2");
}

#[test]
fn global_workspace_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_package(
        root,
        &json!({"name":"root","version":"1.0.0","workspaces":["./packages/*"]}),
    );
    for name in ["a", "b"] {
        write_package(
            &root.join("packages").join(name),
            &json!({"name":name,"version":"1.0.0","scripts":{"test":format!("echo test {name}")}}),
        );
    }
    for args in [
        &["run", "--workspaces"][..],
        &["install", "-w", "a", "-w", "b", "-w", "c"],
        &["install", "--workspace=a", "example"],
        &["update", "--ws"],
        &["uninstall", "--workspace", "b", "example"],
    ] {
        let result = run(root, &json!([]), args, true);
        assert!(!result.status.success(), "{args:?}");
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            error.contains("Workspaces not supported for global packages"),
            "{args:?}: {error}"
        );
        assert!(!modules(root).exists());
    }
    let result = run(
        root,
        &json!([]),
        &["install", "--no-workspaces", "-w", "a"],
        true,
    );
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains("Cannot use --no-workspaces and --workspace")
    );
    let result = run(
        root,
        &json!([{"name":"example","version":"1.0.0"}]),
        &["install", "--workspaces", "--no-workspaces", "example"],
        true,
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(version(&modules(root).join("example")), "1.0.0");
}

#[test]
fn update_global_with_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let nm = modules(root);
    let target = nm.parent().unwrap().join("target");
    let link = nm.join("once");
    let abbrev = nm.join("abbrev");
    write_package(&target, &json!({"name":"once","version":"1.0.0-foo"}));
    write_package(&abbrev, &json!({"name":"abbrev","version":"1.0.0"}));
    #[cfg(unix)]
    std::os::unix::fs::symlink("../target", &link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(r"..\target", &link).unwrap();

    let out = run(
        root,
        &json!([{"name":"abbrev","version":"1.1.1"}]),
        &["update"],
        true,
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(version(&abbrev), "1.1.1");
    assert!(link.is_symlink());
    assert_eq!(link.canonicalize().unwrap(), target.canonicalize().unwrap());
    assert_eq!(version(&link), "1.0.0-foo");
}

#[test]
fn named_global_update_preserves_a_link_to_the_current_version() {
    named_link_update("1.0.0");
}

#[test]
fn named_global_update_preserves_a_link_to_an_older_version() {
    named_link_update("0.9.0");
}

fn named_link_update(installed: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let target = root.join("project");
    let link = modules(root).join("outer");
    let manifest = json!({"name":"outer","version":installed});
    let registry = json!([{"name":"outer","version":"1.0.0"}]);
    let seed = |path: &Path| {
        write_package(path, &manifest);
        fs::write(path.join("local"), "edit").unwrap();
    };
    seed(&target);
    let untouched = root.join("untouched");
    seed(&untouched);
    let exercise = |oracle: Option<&Path>| {
        fs::create_dir_all(modules(root)).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&target, &link).unwrap();
        let original = fs::read_link(&link).unwrap();
        for preview in [true, false] {
            let mut args = vec!["update", "outer", "--long", "--json"];
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(
                report,
                json!({"added":0,"add":[],"removed":0,"remove":[],"changed":0,"change":[],"funding":0,"audited":0})
            );
            assert_eq!(fs::read_link(&link).unwrap(), original);
            compare_prefix(&target, &untouched);
        }
    };
    exercise(None);
    if let Some(script) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let saved = root.join("mod-prefix");
        fs::rename(root.join("prefix"), &saved).unwrap();
        exercise(Some(Path::new(&script)));
        compare_prefix(&saved, &root.join("prefix"));
    }
}

#[cfg(unix)]
#[test]
fn named_global_update_reports_a_dangling_relative_link_without_replacing_it() {
    dangling_link_update(true, "outer", "../missing", false);
}

#[cfg(unix)]
#[test]
fn update_all_reports_a_dangling_relative_link_without_replacing_it() {
    dangling_link_update(false, "outer", "../missing", false);
}

#[cfg(unix)]
#[test]
fn named_global_update_normalizes_a_dangling_absolute_link() {
    dangling_link_update(true, "outer", "../missing", true);
}

#[cfg(unix)]
#[test]
fn update_all_normalizes_a_dangling_absolute_link() {
    dangling_link_update(false, "outer", "../missing", true);
}

#[cfg(unix)]
#[test]
fn named_global_update_normalizes_an_absolute_link_to_a_missing_sibling() {
    dangling_link_update(true, "outer", "missing", true);
}

#[cfg(unix)]
#[test]
fn named_global_update_normalizes_a_scoped_dangling_absolute_link() {
    dangling_link_update(true, "@scope/outer", "../missing", true);
}

#[cfg(unix)]
fn dangling_link_update(named: bool, name: &str, relative: &str, absolute: bool) {
    dangling_link_spelling(named, name, relative, relative, absolute);
}

#[cfg(unix)]
#[test]
fn named_update_normalizes_a_dangling_link_to_a_missing_sibling() {
    dangling_link_spelling(true, "outer", "./missing", "missing", false);
}

#[cfg(unix)]
#[test]
fn update_all_normalizes_a_dangling_link_with_a_dot_before_the_parent() {
    dangling_link_spelling(false, "outer", "./../missing", "../missing", false);
}

#[cfg(unix)]
#[test]
fn named_update_normalizes_a_dangling_link_with_a_dot_after_the_parent() {
    dangling_link_spelling(true, "outer", ".././missing", "../missing", false);
}

#[cfg(unix)]
fn dangling_link_spelling(
    named: bool,
    name: &str,
    relative: &str,
    expected_target: &str,
    absolute: bool,
) {
    let tmp = tempfile::tempdir().unwrap();
    let root = &tmp.path().canonicalize().unwrap();
    let prefix = root.join("prefix");
    let link = modules(root).join(name);
    let entry = json!({"name":name,"path":link});
    let expected = json!({
        "added":0,"add":[],"removed":0,"remove":[],"changed":1,
        "change":[{"from":entry,"to":entry}],"funding":0,"audited":0,
    });
    let registry = json!([{"name":name,"version":"1.0.0"}]);
    let exercise = |oracle: Option<&Path>| {
        let dir = link.parent().unwrap();
        fs::create_dir_all(dir).unwrap();
        let target = match (absolute, relative) {
            (true, "../missing") => dir.parent().unwrap().join("missing"),
            (true, _) => dir.join(relative),
            _ => relative.into(),
        };
        std::os::unix::fs::symlink(&target, &link).unwrap();
        for dry in [true, false] {
            let mut args = vec!["update", "--long", "--json"];
            if named {
                args.push(name);
            }
            if dry {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report, expected);
            assert_eq!(
                fs::read_link(&link).unwrap().as_os_str(),
                if dry {
                    target.as_os_str()
                } else {
                    Path::new(expected_target).as_os_str()
                }
            );
            assert!(!link.try_exists().unwrap());
        }
    };
    exercise(None);
    if let Some(script) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let saved = root.join("mod-prefix");
        fs::rename(&prefix, &saved).unwrap();
        exercise(Some(Path::new(&script)));
        compare_prefix(&saved, &prefix);
    }
}

#[cfg(unix)]
#[test]
fn named_update_replaces_a_dangling_child_without_writing_its_destination() {
    dangling_child_update(Update::Named, false);
}

#[cfg(unix)]
#[test]
fn update_all_replaces_a_dangling_child_without_writing_its_destination() {
    dangling_child_update(Update::All, false);
}

#[cfg(unix)]
#[test]
fn named_update_replaces_an_absolute_dangling_child_with_scripts_disabled() {
    dangling_child_update(Update::NamedIgnored, true);
}

#[cfg(unix)]
#[test]
fn named_update_checks_the_archive_before_replacing_a_dangling_child() {
    dangling_child_update(Update::RejectNamed(Hook::Direct), false);
}

#[cfg(unix)]
#[test]
fn named_update_replaces_two_dangling_children_without_writing_destinations() {
    dangling_siblings(Update::Named, false, LinkSibling::Broken);
}

#[cfg(unix)]
#[test]
fn update_all_replaces_two_dangling_children_without_writing_destinations() {
    dangling_siblings(Update::All, false, LinkSibling::Broken);
}

#[cfg(unix)]
#[test]
fn named_update_checks_both_archives_before_replacing_two_dangling_children() {
    dangling_siblings(Update::RejectNamed(Hook::Other), false, LinkSibling::Broken);
}

#[cfg(unix)]
#[test]
fn named_update_retains_an_edited_sibling_of_a_dangling_child() {
    dangling_siblings(Update::Named, false, LinkSibling::Installed);
}

#[cfg(unix)]
#[test]
fn update_all_refreshes_an_edited_sibling_of_a_dangling_child() {
    dangling_siblings(Update::All, false, LinkSibling::Installed);
}

#[cfg(unix)]
enum LinkSibling {
    None,
    Broken,
    Installed,
}

#[cfg(unix)]
fn dangling_child_update(update: Update, absolute: bool) {
    dangling_siblings(update, absolute, LinkSibling::None);
}

#[cfg(unix)]
fn dangling_siblings(update: Update, absolute: bool, sibling: LinkSibling) {
    let tmp = tempfile::tempdir().unwrap();
    let root = &tmp.path().canonicalize().unwrap();
    let prefix = root.join("prefix");
    let parent = modules(root).join("outer");
    let child = parent.join("node_modules/keep");
    let target = parent.join("missing");
    let raw = if absolute {
        target.clone()
    } else {
        PathBuf::from("../missing")
    };
    let second = parent.join("node_modules/util");
    let second_target = parent.join("other");
    let all = matches!(update, Update::All);
    let broken = matches!(sibling, LinkSibling::Broken);
    let installed = matches!(sibling, LinkSibling::Installed);
    let mut outer = json!({"name":"outer","version":"1.0.0","dependencies":{"keep":"1"}});
    let util = json!({"name":"util","version":"1.0.0"});
    let registry = if broken || installed {
        outer["dependencies"]["util"] = json!("1");
        json!([outer, {"name":"keep","version":"1.0.0"}, util])
    } else {
        json!([outer, {"name":"keep","version":"1.0.0"}])
    };
    let seed = |base: &Path| {
        let dir = modules(base).join("outer");
        write_package(&dir, &outer);
        fs::write(dir.join("local"), "edit").unwrap();
        fs::create_dir(dir.join("node_modules")).unwrap();
        std::os::unix::fs::symlink(&raw, dir.join("node_modules/keep")).unwrap();
        let path = dir.join("node_modules/util");
        if broken {
            std::os::unix::fs::symlink(&second_target, path).unwrap();
        } else if installed {
            write_package(&path, &util);
            fs::write(path.join("local"), "edit").unwrap();
        }
    };
    let untouched = root.join("untouched");
    seed(&untouched);
    if let Update::RejectNamed(hook) = update {
        seed(root);
        let name = if matches!(hook, Hook::Other) {
            "util"
        } else {
            "keep"
        };
        return reject_unexpected_hook(root, registry, name, true);
    }
    let entry = json!({"name":"outer","version":"1.0.0","path":parent});
    let mut changes = vec![json!({"from":entry,"to":entry})];
    if broken || (installed && all) {
        let to = json!({"name":"util","version":"1.0.0","path":second});
        let from = if broken {
            json!({"name":"util","path":second})
        } else {
            to.clone()
        };
        changes.push(json!({"from":from,"to":to}));
    }
    changes.push(json!({"from":{"name":"keep","path":child},
        "to":{"name":"keep","path":child,"version":"1.0.0"}}));
    let expected = json!({
        "added":0,"add":[],"removed":0,"remove":[],"changed":changes.len(),"funding":0,"audited":0,
        "change": changes
    });
    let exercise = |oracle: Option<&Path>| {
        seed(root);
        for dry in [true, false] {
            let mut args = vec!["update", "--json", "--long"];
            if !matches!(update, Update::All) {
                args.push("outer");
            }
            if !matches!(update, Update::NamedIgnored) {
                args.push("--ignore-scripts=false");
            }
            if dry {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            if oracle.is_some() && changes.len() == 3 && report != expected {
                // npm can load either sibling first. Both native
                // phases must use the same descending slot order.
                let mut alternate = expected.clone();
                alternate["change"].as_array_mut().unwrap().swap(1, 2);
                assert_eq!(report, alternate);
            } else {
                assert_eq!(report, expected);
            }
            for path in [&target, &second_target] {
                assert!(
                    path.symlink_metadata()
                        .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
                );
            }
            if dry {
                compare_prefix(&prefix, &untouched.join("prefix"));
            }
        }
        assert!(!parent.join("local").exists());
        assert!(child.symlink_metadata().unwrap().is_dir());
        assert_eq!(version(&child), "1.0.0");
        if broken || installed {
            assert!(second.symlink_metadata().unwrap().is_dir());
            assert_eq!(version(&second), "1.0.0");
            if installed && !all {
                assert_eq!(fs::read_to_string(second.join("local")).unwrap(), "edit");
            } else {
                assert!(!second.join("local").exists());
            }
        }
    };
    exercise(None);
    if let Some(script) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let saved = root.join("mod-prefix");
        fs::rename(&prefix, &saved).unwrap();
        exercise(Some(Path::new(&script)));
        compare_prefix(&saved, &prefix);
    }
}

#[cfg(unix)]
#[test]
fn dangling_link_rewrite_requires_an_absent_direct_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let root = &tmp.path().canonicalize().unwrap();
    let dir = modules(root);
    fs::create_dir_all(&dir).unwrap();
    let link = dir.join("outer");
    let target = dir.join("indirect");
    std::os::unix::fs::symlink("../missing", &target).unwrap();
    for raw in [
        target.clone(),
        dir.join("../missing"),
        root.join("missing"),
        PathBuf::from("./indirect"),
        PathBuf::from("./../../missing"),
        PathBuf::from("./missing/"),
        PathBuf::from("./missing/."),
        PathBuf::from("indirect/../missing"),
    ] {
        std::os::unix::fs::symlink(&raw, &link).unwrap();
        let out = run(
            root,
            &json!([]),
            &["update", "outer", "--long", "--json"],
            true,
        );
        assert!(out.status.success(), "{out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["changed"], 0);
        assert_eq!(fs::read_link(&link).unwrap().as_os_str(), raw.as_os_str());
        assert_eq!(fs::read_link(&target).unwrap(), Path::new("../missing"));
        assert!(!link.try_exists().unwrap());
        fs::remove_file(&link).unwrap();
    }
}

#[test]
fn named_global_update_rejects_a_linked_scope_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let target = root.join("outside");
    let pkg = json!({"name":"@scope/outer","version":"1.0.0"});
    write_package(&target.join("outer"), &pkg);
    fs::create_dir_all(modules(root)).unwrap();
    let scope = modules(root).join("@scope");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &scope).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&target, &scope).unwrap();
    let out = run(
        root,
        &json!([pkg]),
        &["update", "@scope/outer", "--json"],
        true,
    );
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("EINVALIDLOCATION"),
        "{out:?}"
    );
    assert!(scope.is_symlink());
    assert_eq!(
        scope.canonicalize().unwrap(),
        target.canonicalize().unwrap()
    );
    assert_eq!(version(&target.join("outer")), "1.0.0");
}

#[test]
fn resolve_global_link_from_cwd() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().join("lib/my-project");
    let dep = tmp.path().join("linked-dep");
    fs::create_dir_all(&cwd).unwrap();
    write_package(&dep, &json!({"name":"linked-dep","version":"1.0.0"}));
    let spec = "file:../../linked-dep";
    let out = run(&cwd, &json!([]), &["install", spec], true);
    assert!(out.status.success(), "{out:?}");
    let link = modules(&cwd).join("linked-dep");
    assert!(link.is_symlink());
    let target = link.canonicalize().unwrap();
    assert_eq!(target, dep.canonicalize().unwrap());
    let resolved = modpkg_arborist::relpath::relpath(&cwd.canonicalize().unwrap(), &target);
    assert_eq!(format!("file:{resolved}"), spec);
    assert_eq!(version(&link), "1.0.0");
}

#[test]
fn global_update_rejects_non_names() {
    let tmp = tempfile::tempdir().unwrap();
    for spec in [
        "once@1.4.0",
        "once@next",
        "once@^1.0.0",
        "once@>=2.0.0",
        "once@2",
    ] {
        let out = run(tmp.path(), &json!([]), &["update", spec], true);
        assert!(!out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("EUPDATEARGS"),
            "{out:?}"
        );
    }
}

#[test]
fn current_global_parent_refreshes_unpinned_packages() {
    let actual = refresh_leaves(None);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let expected = refresh_leaves(Some(Path::new(&oracle)));
        compare_prefix(
            &actual.path().join("prefix"),
            &expected.path().join("prefix"),
        );
    }
}

// Compare the complete disposable prefix, including unexpected hidden files.
// Compare literal symlink text without following links into another tree.
fn compare_prefix(actual: &Path, expected: &Path) {
    let a = actual.symlink_metadata().unwrap();
    let b = expected.symlink_metadata().unwrap();
    assert_eq!(a.file_type(), b.file_type(), "{}", expected.display());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(a.permissions().mode(), b.permissions().mode(), "{actual:?}");
    }
    if a.is_symlink() {
        let link = fs::read_link(actual).unwrap();
        assert_eq!(link, fs::read_link(expected).unwrap());
        return;
    }
    if a.is_file() {
        assert_eq!(
            fs::read(actual).unwrap(),
            fs::read(expected).unwrap(),
            "{actual:?}"
        );
        return;
    }
    assert!(a.is_dir(), "{actual:?}");
    let names = |root: &Path| {
        let mut names: Vec<_> = fs::read_dir(root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let files = names(actual);
    assert_eq!(files, names(expected), "{actual:?}");
    for file in files {
        compare_prefix(&actual.join(&file), &expected.join(&file));
    }
}

fn refresh_leaves(oracle: Option<&Path>) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let parent = modules(root).join("once");
    let nested = parent.join("node_modules");
    let wrappy = nested.join("wrappy");
    let keep = nested.join("keep");
    let current = json!({
        "name":"once","version":"1.4.0","dependencies":{"wrappy":"1","keep":"1"}
    });
    let unchanged = json!({"name":"keep","version":"1.0.0"});
    write_package(&parent, &current);
    write_package(&wrappy, &json!({"name":"wrappy","version":"1.0.1"}));
    write_package(&keep, &unchanged);
    for path in [&parent, &keep] {
        fs::write(path.join("local"), "retained").unwrap();
    }
    let registry = json!([current, unchanged, {"name":"wrappy","version":"1.0.2"}]);
    for args in [&["update", "--dry-run"][..], &["update", "once"]] {
        let out = invoke(root, &registry, args, true, oracle);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(version(&wrappy), "1.0.1");
        if args.contains(&"--dry-run") {
            for path in [&parent, &keep] {
                assert_eq!(fs::read_to_string(path.join("local")).unwrap(), "retained");
            }
        }
    }
    let out = invoke(root, &registry, &["update"], true, oracle);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(version(&wrappy), "1.0.2");
    for path in [&parent, &keep] {
        assert!(!path.join("local").exists(), "{path:?}");
    }
    tmp
}

#[test]
fn current_global_parent_repairs_missing_leaf_without_overwriting_unknown_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let parent = modules(root).join("once");
    let nested = parent.join("node_modules");
    let leaf = nested.join("wrappy");
    let current = json!({"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}});
    write_package(&parent, &current);
    let registry = json!([current, {"name":"wrappy","version":"1.0.2"}]);
    let preview = run(root, &registry, &["update", "--dry-run"], true);
    assert!(preview.status.success(), "{preview:?}");
    assert!(!nested.exists());
    let update = run(root, &registry, &["update"], true);
    assert!(update.status.success(), "{update:?}");
    assert_eq!(version(&leaf), "1.0.2");
    fs::remove_dir_all(&leaf).unwrap();
    fs::write(&leaf, "local").unwrap();
    let blocked = run(root, &registry, &["update"], true);
    assert!(!blocked.status.success());
    assert_eq!(fs::read_to_string(&leaf).unwrap(), "local");
}

#[test]
fn nested_update_runs_only_the_selected_leaf_and_rolls_back_on_failure() {
    for fail in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let parent = modules(root).join("once");
        let leaf = parent.join("node_modules/wrappy");
        let current = json!({
            "name":"once","version":"1.4.0","dependencies":{"wrappy":"1"},
            "scripts":{"install":"exit 17"}
        });
        write_package(&parent, &current);
        write_package(&leaf, &json!({"name":"wrappy","version":"1.0.1"}));
        let hook = if fail { "exit 13" } else { "echo leaf>ran" };
        let registry = json!([current, {
            "name":"wrappy","version":"1.0.2","scripts":{"install":hook}
        }]);
        let out = run(
            root,
            &registry,
            &["update", "--ignore-scripts=false", "--allow-scripts=wrappy"],
            true,
        );
        assert_eq!(out.status.success(), !fail, "{out:?}");
        let base = modules(root);
        assert!(!base.parent().unwrap().join("package-lock.json").exists());
        if fail {
            assert_eq!(version(&leaf), "1.0.1");
            assert!(!leaf.join("ran").exists());
        } else {
            assert_eq!(version(&leaf), "1.0.2");
            assert_eq!(
                fs::read_to_string(leaf.join("ran"))
                    .ok()
                    .as_deref()
                    .map(str::trim),
                Some("leaf"),
                "{out:?}"
            );
        }
    }
}

#[test]
fn global_leaf_refresh_does_not_infer_approval_from_staged_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let parent = modules(root).join("once");
    let leaf = parent.join("node_modules/wrappy");
    let current = json!({"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}});
    write_package(&parent, &current);
    write_package(&leaf, &json!({"name":"wrappy","version":"1.0.1"}));
    let registry = json!([current, {
        "name":"wrappy","version":"1.0.2",
        "scripts":{"install":"exit 13"}
    }]);
    let out = run(
        root,
        &registry,
        &["update", "--ignore-scripts=false", "--strict-allow-scripts"],
        true,
    );
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("wrappy"));
    assert_eq!(version(&leaf), "1.0.1");
}

#[test]
fn current_global_parent_refreshes_deep_conflicting_leaves() {
    for installed in ["1.4.0", "1.3.1"] {
        let actual = conflicting_leaves(None, installed);
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let expected = conflicting_leaves(Some(Path::new(&oracle)), installed);
            compare_prefix(
                &actual.path().join("prefix"),
                &expected.path().join("prefix"),
            );
        }
    }
}

fn conflicting_leaves(oracle: Option<&Path>, installed: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let parent = modules(root).join("outer");
    let nested = parent.join("node_modules");
    let once = nested.join("once");
    let leaf = once.join("node_modules/wrappy");
    let shared = nested.join("wrappy");
    let outer = json!({
        "name":"outer","version":"1.0.0","dependencies":{"once":"1","wrappy":"2"}
    });
    let current = json!({"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}});
    let pinned = json!({"name":"wrappy","version":"2.0.0"});
    write_package(&parent, &outer);
    let mut previous = current.clone();
    previous["version"] = installed.into();
    write_package(&once, &previous);
    write_package(&shared, &pinned);
    write_package(&leaf, &json!({"name":"wrappy","version":"1.0.1"}));
    fs::write(once.join("local"), "keep").unwrap();
    let registry = json!([outer, current, {"name":"wrappy","version":"1.0.2"}, pinned]);
    let preview = invoke(root, &registry, &["update", "--dry-run"], true, oracle);
    assert!(preview.status.success(), "{preview:?}");
    assert_eq!(version(&once), installed);
    assert_eq!(version(&leaf), "1.0.1");
    assert!(once.join("local").exists());
    let out = invoke(root, &registry, &["update"], true, oracle);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(version(&once), "1.4.0");
    assert_eq!(version(&leaf), "1.0.2", "{out:?}");
    assert_eq!(version(&shared), "2.0.0");
    assert!(!once.join("local").exists());
    tmp
}

#[test]
fn global_uninstall_reports_the_whole_removed_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let parent = modules(root).join("once");
    let child = parent.join("node_modules/wrappy");
    let registry = json!([]);
    let seed = || {
        write_package(
            &parent,
            &json!({"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}}),
        );
        write_package(&child, &json!({"name":"wrappy","version":"1.0.2"}));
    };
    let check = |oracle: Option<&Path>| {
        seed();
        let mut reports = Vec::new();
        for (preview, count) in [(true, 2), (false, 2), (false, 0)] {
            let mut args = vec!["uninstall", "once", "--json"];
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["removed"], count, "{report}");
            if count == 2 {
                assert_eq!(report["remove"][0]["name"], "once");
                assert_eq!(report["remove"][1]["name"], "wrappy");
            }
            assert_eq!(report["remove"].as_array().unwrap().len(), count);
            assert_eq!(report["added"], 0);
            assert_eq!(report["changed"], 0);
            assert_eq!(parent.exists(), preview);
            assert_eq!(child.exists(), preview);
            reports.push(report);
        }
        reports
    };
    let actual = check(None);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        assert_eq!(actual, check(Some(Path::new(&oracle))));
    }
}

#[test]
fn global_uninstall_validates_all_targets_before_retiring_any() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let modules = modules(root);
    let once = modules.join("once");
    let other = modules.join("second");
    write_package(&once, &json!({"name":"once","version":"1.4.0"}));
    write_package(&other, &json!({"name":"unexpected","version":"1.0.0"}));
    let args = ["uninstall", "once", "second"];
    let out = run(root, &json!([]), &args, true);
    assert!(!out.status.success(), "{out:?}");
    assert_eq!(version(&once), "1.4.0");
    assert_eq!(version(&other), "1.0.0");
}

#[test]
fn current_global_parent_refreshes_an_invalid_direct_leaf_and_its_parent() {
    invalid_named_update(&["keep"], &["keep"]);
}

#[test]
fn current_global_parent_refreshes_an_invalid_direct_leaf_beside_a_satisfier() {
    invalid_named_update(&["keep", "tool"], &["tool"]);
}

#[test]
fn current_global_parent_refreshes_two_invalid_direct_leaves() {
    invalid_named_update(&["keep", "tool"], &["tool", "keep"]);
}

#[test]
fn current_global_parent_refreshes_a_shared_invalid_direct_leaf_once() {
    invalid_named_update_graph(&["keep", "tool"], &["tool"], &[("keep", "tool", "1")], &[]);
}

#[test]
fn current_global_parent_refreshes_a_shared_invalid_direct_leaf_with_two_ranges() {
    invalid_named_update_graph(&["keep", "tool"], &["tool"], &[("keep", "tool", "^1")], &[]);
}

#[test]
fn current_global_parent_repairs_a_leaf_still_valid_for_a_sibling() {
    invalid_named_update_graph(&["keep", "tool"], &["tool"], &[("keep", "tool", "*")], &[]);
}

#[test]
fn current_global_parent_refreshes_an_invalid_leaf_and_a_missing_direct_request() {
    invalid_named_update_graph(
        &["keep", "tool"],
        &["tool"],
        &[("outer", "once", "1")],
        &["once"],
    );
}

#[test]
fn current_global_parent_refreshes_an_invalid_leaf_and_a_missing_hoist() {
    invalid_named_update_graph(
        &["keep", "tool"],
        &["tool"],
        &[("keep", "once", "1")],
        &["once"],
    );
}

#[test]
fn current_global_parent_refreshes_an_invalid_leaf_and_a_missing_direct_chain() {
    invalid_named_update_graph(
        &["keep", "tool"],
        &["tool"],
        &[("outer", "once", "1"), ("once", "alpha", "1")],
        &["alpha", "once"],
    );
}

#[test]
fn current_global_parent_refreshes_an_invalid_leaf_and_a_missing_hoisted_chain() {
    invalid_named_update_graph(
        &["keep", "tool"],
        &["tool"],
        &[("keep", "once", "1"), ("once", "alpha", "1")],
        &["alpha", "once"],
    );
}

#[test]
fn current_global_parent_refreshes_an_invalid_leaf_and_retains_an_older_sibling() {
    invalid_update_with_offers(&["keep", "tool"], &["tool"], &[], &[], &["keep"]);
}

#[test]
fn current_global_parent_refreshes_an_invalid_leaf_and_retains_an_older_owner() {
    invalid_update_with_offers(
        &["keep", "tool"],
        &["tool"],
        &[("keep", "tool", "1")],
        &[],
        &["keep"],
    );
}

#[test]
fn current_global_parent_repairs_a_leaf_and_retains_an_older_shared_sibling() {
    invalid_update_with_offers(
        &["keep", "third", "tool"],
        &["tool"],
        &[("third", "keep", "1")],
        &[],
        &["keep"],
    );
}

#[test]
fn current_global_parent_repairs_a_leaf_and_retains_an_older_cycle_member() {
    invalid_update_with_offers(
        &["keep", "third", "tool"],
        &["tool"],
        &[("third", "keep", "1"), ("keep", "third", "1")],
        &[],
        &["keep"],
    );
}

fn invalid_named_update(children: &[&str], invalid: &[&str]) {
    invalid_named_update_graph(children, invalid, &[], &[]);
}

fn invalid_named_update_graph(
    children: &[&str],
    invalid: &[&str],
    edges: &[(&str, &str, &str)],
    additions: &[&str],
) {
    invalid_update_with_offers(children, invalid, edges, additions, &[]);
}

#[test]
fn current_global_parent_refreshes_an_invalid_owner_and_its_private_dependency() {
    invalid_owner_update(&[("tool", "keep", "1")], &["keep"]);
}

#[test]
fn current_global_parent_preserves_the_external_consumer_of_an_invalid_owner_dependency() {
    invalid_owner_update(&[("tool", "keep", "1"), ("third", "keep", "1")], &[]);
}

#[test]
fn current_global_parent_refreshes_the_private_chain_of_an_invalid_owner() {
    invalid_owner_update(
        &[("tool", "keep", "1"), ("keep", "third", "1")],
        &["third", "keep"],
    );
}

#[test]
fn current_global_parent_refreshes_the_private_hoist_of_an_invalid_owner() {
    invalid_update_with_replacements(
        &["keep", "third", "tool"],
        &["tool"],
        &[("tool", "keep", "1")],
        &[],
        &[],
        &["keep"],
        &["keep"],
    );
}

#[test]
fn current_global_parent_keeps_the_dependencies_of_an_invalid_owner_with_a_valid_consumer() {
    invalid_owner_update(&[("tool", "keep", "1"), ("third", "tool", "*")], &[]);
}

#[test]
fn current_global_parent_keeps_the_private_hoist_of_an_invalid_owner_with_a_valid_consumer() {
    invalid_update_with_replacements(
        &["keep", "third", "tool"],
        &["tool"],
        &[("tool", "keep", "1"), ("third", "tool", "*")],
        &[],
        &[],
        &[],
        &["keep"],
    );
}

#[test]
fn current_global_parent_keeps_a_hoist_shared_outside_the_invalid_branch() {
    invalid_update_with_replacements(
        &["keep", "third", "tool"],
        &["tool"],
        &[("tool", "keep", "1"), ("third", "keep", "1")],
        &[],
        &[],
        &[],
        &["keep"],
    );
}

#[test]
fn current_global_parent_keeps_an_externally_requested_cycle_through_a_hoist() {
    invalid_owner_cycle("keep", "1");
}

#[test]
fn current_global_parent_keeps_an_externally_requested_cycle_through_the_invalid_owner() {
    invalid_owner_cycle("tool", "*");
}

fn invalid_owner_cycle(target: &str, spec: &str) {
    invalid_update_with_replacements(
        &["keep", "third", "tool", "fourth"],
        &["tool"],
        &[
            ("tool", "keep", "1"),
            ("keep", "third", "1"),
            ("third", target, spec),
            ("fourth", "third", "1"),
        ],
        &[],
        &[],
        &[],
        &["keep"],
    );
}

#[test]
fn current_global_parent_keeps_a_transitive_hoist_shared_by_an_outside_consumer() {
    shared_hoist_chain(&[]);
}

#[test]
fn current_global_parent_keeps_a_shared_cycle_of_two_transitive_hoists() {
    shared_hoist_chain(&[("third", "keep", "1")]);
}

#[test]
fn current_global_parent_keeps_a_shared_chain_pointing_back_to_the_invalid_owner() {
    shared_hoist_chain(&[("third", "tool", "*")]);
}

fn shared_hoist_chain(extra: &[(&str, &str, &str)]) {
    let mut edges = vec![
        ("tool", "keep", "1"),
        ("keep", "third", "1"),
        ("fourth", "keep", "1"),
    ];
    edges.extend_from_slice(extra);
    invalid_update_with_replacements(
        &["keep", "third", "tool", "fourth"],
        &["tool"],
        &edges,
        &[],
        &[],
        &[],
        &["keep", "third"],
    );
}

fn invalid_owner_update(edges: &[(&str, &str, &str)], refreshed: &[&str]) {
    invalid_update_with_replacements(
        &["keep", "third", "tool"],
        &["tool"],
        edges,
        &[],
        &[],
        refreshed,
        &[],
    );
}

fn invalid_update_with_offers(
    children: &[&str],
    invalid: &[&str],
    edges: &[(&str, &str, &str)],
    additions: &[&str],
    newer: &[&str],
) {
    invalid_update_with_replacements(children, invalid, edges, additions, newer, &[], &[]);
}

fn invalid_update_with_replacements(
    children: &[&str],
    invalid: &[&str],
    edges: &[(&str, &str, &str)],
    additions: &[&str],
    newer: &[&str],
    refreshed: &[&str],
    hoisted: &[&str],
) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let manifest = |name: &str, version: &str| {
        let mut pkg = json!({"name":name,"version":version});
        for &(from, key, spec) in edges {
            if name == from {
                pkg["dependencies"][key] = json!(spec);
            }
        }
        pkg
    };
    let mut owner = manifest("outer", "1.0.0");
    let mut packages = Vec::new();
    for name in additions {
        packages.push(manifest(name, "1.0.0"));
    }
    for name in children {
        if !hoisted.contains(name) {
            owner["dependencies"][*name] = json!("1");
        }
        packages.push(manifest(
            name,
            if newer.contains(name) {
                "1.1.0"
            } else {
                "1.0.0"
            },
        ));
    }
    packages.push(owner.clone());
    let registry = Value::Array(packages);
    let seed = |base: &Path| {
        let parent = modules(base).join("outer");
        write_package(&parent, &owner);
        fs::write(parent.join("local"), "edit").unwrap();
        for name in children {
            let version = if invalid.contains(name) {
                "2.0.0"
            } else {
                "1.0.0"
            };
            let dir = parent.join("node_modules").join(name);
            write_package(&dir, &manifest(name, version));
            fs::write(dir.join("local"), "edit").unwrap();
        }
    };
    let untouched = root.join("untouched");
    seed(&untouched);
    let exercise = |oracle: Option<&Path>| {
        seed(root);
        let parent = modules(root).join("outer");
        let nested = parent.join("node_modules");
        let outer = json!({"name":"outer","version":"1.0.0","path":parent});
        let mut changes = vec![json!({"from":outer,"to":outer})];
        for name in invalid {
            changes.push(json!({
                "from":{"name":name,"version":"2.0.0","path":nested.join(name.split('/').collect::<PathBuf>())},
                "to":{"name":name,"version":"1.0.0","path":nested.join(name.split('/').collect::<PathBuf>())}
            }));
        }
        for name in refreshed {
            let entry = json!({"name":name,"version":"1.0.0","path":nested.join(name.split('/').collect::<PathBuf>())});
            changes.push(json!({"from":entry,"to":entry}));
        }
        let add: Vec<_> = additions
            .iter()
            .map(|name| json!({"name":name,"version":"1.0.0","path":nested.join(name.split('/').collect::<PathBuf>())}))
            .collect();
        let expected = json!({"add":add,"added":add.len(),"remove":[],"removed":0,"change":changes,"changed":changes.len(),"funding":0,"audited":0});
        for preview in [true, false] {
            let mut args = vec!["update", "outer", "--long", "--json"];
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            // npm emitted both sibling orders for two invalid leaves
            // and for the invalid owner with a private dependency, with
            // or without a direct root request. Keep the parent first
            // and require a fixed native preview and write order.
            let pair = invalid == ["tool", "keep"]
                || (invalid == ["tool"]
                    && refreshed == ["keep"]
                    && children == ["keep", "third", "tool"]);
            let chain = refreshed == ["third", "keep"] && hoisted.is_empty();
            if oracle.is_some() && chain && report != expected {
                // The pinned CLI emitted all six sibling permutations
                // for this chain. Keep the parent fixed and compare
                // every field of all three complete child events.
                let mut normalized = report;
                let changes = normalized["change"].as_array_mut().unwrap();
                assert_eq!(changes.len(), 4);
                changes[1..].sort_by(|left, right| {
                    right["to"]["name"]
                        .as_str()
                        .cmp(&left["to"]["name"].as_str())
                });
                assert_eq!(normalized, expected, "oracle={oracle:?}, preview={preview}");
            } else if oracle.is_some() && pair && report != expected {
                let mut alternate = expected.clone();
                alternate["change"].as_array_mut().unwrap().swap(1, 2);
                assert_eq!(report, alternate, "oracle={oracle:?}, preview={preview}");
            } else {
                assert_eq!(report, expected, "oracle={oracle:?}, preview={preview}");
            }
            if preview {
                compare_prefix(&prefix, &untouched.join("prefix"));
            }
        }
        assert!(!parent.join("local").exists());
        for name in additions {
            assert_eq!(version(&nested.join(name)), "1.0.0");
        }
        for name in children {
            let dir = nested.join(name);
            assert_eq!(version(&dir), "1.0.0");
            assert_eq!(
                dir.join("local").exists(),
                !invalid.contains(name) && !refreshed.contains(name)
            );
        }
    };
    exercise(None);
    if let Some(script) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let saved = root.join("mod-prefix");
        fs::rename(&prefix, &saved).unwrap();
        exercise(Some(Path::new(&script)));
        compare_prefix(&saved, &prefix);
    }
}

#[test]
fn current_global_parent_refreshes_only_unsatisfied_direct_edges_by_name() {
    let check = |oracle: Option<&Path>| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let parent = modules(root).join("outer");
        let leaf = parent.join("node_modules/wrappy");
        let other = parent.join("node_modules/abbrev");
        let current = json!({
            "name":"outer","version":"1.0.0","dependencies":{"wrappy":"1","abbrev":"1"}
        });
        let registry = json!([
            current,
            {"name":"wrappy","version":"1.0.2"},
            {"name":"abbrev","version":"1.0.0"},
            {"name":"abbrev","version":"1.1.1"}
        ]);
        write_package(&parent, &current);
        write_package(&other, &json!({"name":"abbrev","version":"1.0.0"}));
        fs::write(other.join("local"), "keep").unwrap();
        for step in 0..3 {
            let mut args = vec!["update", "outer"];
            if step == 0 {
                args.push("--dry-run");
            } else if step == 2 {
                write_package(&leaf, &json!({"name":"wrappy","version":"2.0.0"}));
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            if args.contains(&"--dry-run") {
                assert!(!leaf.exists());
            } else {
                assert_eq!(version(&leaf), "1.0.2");
            }
            assert_eq!(version(&other), "1.0.0");
            assert_eq!(fs::read_to_string(other.join("local")).unwrap(), "keep");
        }
    };
    check(None);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        check(Some(Path::new(&oracle)));
    }
}

#[test]
fn global_uninstall_reports_only_the_link_and_preserves_its_target() {
    let check = |oracle: Option<&Path>| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let target = root.join("project");
        let child = target.join("node_modules/wrappy");
        let link = modules(root).join("once");
        write_package(
            &target,
            &json!({"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}}),
        );
        write_package(&child, &json!({"name":"wrappy","version":"1.0.2"}));
        fs::write(target.join("local"), "keep").unwrap();
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&target, &link).unwrap();

        for preview in [true, false] {
            let mut args = vec!["uninstall", "once", "--json"];
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &json!([]), &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["removed"], 1, "{report}");
            assert_eq!(report["remove"][0]["name"], "once");
            assert_eq!(link.is_symlink(), preview);
            assert_eq!(fs::read_to_string(target.join("local")).unwrap(), "keep");
            assert_eq!(version(&target), "1.4.0");
            assert_eq!(version(&child), "1.0.2");
        }
    };
    check(None);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        check(Some(Path::new(&oracle)));
    }
}

#[test]
fn current_global_parent_refreshes_install_and_update_reports() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = modules(root).join("abbrev");
    // The registry fixture uses the first version as the latest tag.
    let registry = json!([
        {"name":"abbrev","version":"1.1.1"},
        {"name":"abbrev","version":"1.0.0"}
    ]);
    let sequence = |oracle: Option<&Path>| {
        // Both clients start with an existing, empty global prefix. npm
        // performs lstat on the explicit prefix even during a dry run.
        fs::create_dir_all(modules(root)).unwrap();
        let mut reports = Vec::new();
        for (action, spec, preview, expected) in [
            ("install", "abbrev@1.0.0", true, None),
            ("install", "abbrev@1.0.0", false, Some("1.0.0")),
            ("update", "abbrev", true, Some("1.0.0")),
            ("update", "abbrev", false, Some("1.1.1")),
        ] {
            let mut args = vec![action, spec, "--json"];
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            if action == "install" {
                assert_eq!(report["added"], 1, "{report}");
                assert_eq!(report["add"][0]["name"], "abbrev");
                assert_eq!(report["add"][0]["version"], "1.0.0");
            } else {
                assert_eq!(report["changed"], 1, "{report}");
                assert_eq!(report["change"][0]["from"]["version"], "1.0.0");
                assert_eq!(report["change"][0]["to"]["version"], "1.1.1");
            }
            if let Some(expected) = expected {
                assert_eq!(version(&path), expected);
            } else {
                assert!(!path.exists());
            }
            reports.push(report);
        }
        reports
    };
    let actual = sequence(None);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        fs::remove_dir_all(root.join("prefix")).unwrap();
        assert_eq!(actual, sequence(Some(Path::new(&oracle))));
    }
}

#[test]
fn current_global_parent_refreshes_missing_nested_leaf_by_name() {
    let check = |oracle: Option<&Path>| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let parent = modules(root).join("outer");
        let nested = parent.join("node_modules");
        let once = nested.join("once");
        let leaf = once.join("node_modules/wrappy");
        let shared = nested.join("wrappy");
        let outer = json!({
            "name":"outer","version":"1.0.0","dependencies":{"once":"1","wrappy":"2"}
        });
        let current = json!({"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}});
        let pinned = json!({"name":"wrappy","version":"2.0.0"});
        write_package(&parent, &outer);
        write_package(&once, &current);
        write_package(&shared, &pinned);
        fs::write(once.join("local"), "keep").unwrap();
        let registry = json!([outer, current, {"name":"wrappy","version":"1.0.2"}, pinned]);
        let out = invoke(root, &registry, &["update", "outer"], true, oracle);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(version(&leaf), "1.0.2");
        assert_eq!(version(&shared), "2.0.0");
        assert_eq!(fs::read_to_string(once.join("local")).unwrap(), "keep");
    };
    check(None);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        check(Some(Path::new(&oracle)));
    }
}

#[test]
fn current_global_parent_refreshes_missing_prefix_diagnostic() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let packages = json!([{"name":"abbrev","version":"1.1.1"}]);
    let args = ["install", "abbrev", "--dry-run", "--json", "--logs-max=0"];
    let check = |oracle: Option<&Path>| {
        let out = invoke(root, &packages, &args, true, oracle);
        assert!(!out.status.success(), "{out:?}");
        assert!(!root.join("prefix").exists());
        let error: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(error["error"]["code"], "ENOENT");
        assert!(String::from_utf8_lossy(&out.stderr).contains("syscall lstat"));
        out
    };
    let actual = check(None);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let expected = check(Some(Path::new(&oracle)));
        let brand = |bytes| {
            String::from_utf8(bytes)
                .unwrap()
                .replace("npm error", "mod error")
                .replace("to npm not being", "to mod not being")
        };
        assert_eq!(actual.status.code(), expected.status.code());
        assert_eq!(brand(actual.stdout), brand(expected.stdout));
        assert_eq!(brand(actual.stderr), brand(expected.stderr));
    }
}

#[test]
fn current_global_parent_refreshes_bare_install_as_a_project_link() {
    let check = |oracle: Option<&Path>| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let path = modules(root).join("@org/tool");
        fs::create_dir_all(modules(root)).unwrap();
        write_package(root, &json!({"name":"@org/tool","version":"1.0.0"}));
        let before = fs::read(root.join("package.json")).unwrap();
        for preview in [true, false] {
            let mut args = vec!["install", "--json"];
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &json!([]), &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(path.is_symlink(), !preview);
            assert_eq!(fs::read(root.join("package.json")).unwrap(), before);
            assert!(!root.join("package-lock.json").exists());
        }
        assert_eq!(path.canonicalize().unwrap(), root.canonicalize().unwrap());
        fs::read_link(path).unwrap()
    };
    let target = check(None);
    #[cfg(unix)]
    assert!(target.is_relative());
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let expected = check(Some(Path::new(&oracle)));
        if cfg!(unix) {
            assert_eq!(expected, target);
        }
    }
}

#[test]
fn current_global_parent_refreshes_separate_option_operands() {
    let check = |oracle: Option<&Path>| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(modules(root)).unwrap();
        let registry = json!([{"name":"abbrev","version":"1.1.1"}]);
        let args = [
            "install",
            "abbrev",
            "--tag",
            "latest",
            "--userconfig",
            "./user.npmrc",
            "--fetch-timeout",
            "5000",
            "--json",
        ];
        let out = invoke(root, &registry, &args, true, oracle);
        assert!(out.status.success(), "{out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["added"], 1, "{report}");
        assert_eq!(report["add"][0]["name"], "abbrev");
        assert_eq!(version(&modules(root).join("abbrev")), "1.1.1");
        assert_eq!(fs::read_dir(modules(root)).unwrap().count(), 1);
    };
    check(None);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        check(Some(Path::new(&oracle)));
    }
}

#[test]
fn current_global_parent_refreshes_added_and_removed_descendants_on_upgrade() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let parent = modules(root).join("parent");
    let old = parent.join("node_modules/old-child");
    let new = parent.join("node_modules/new-child");
    let registry = json!([
        {"name":"parent","version":"2.0.0","dependencies":{"new-child":"1"}},
        {"name":"new-child","version":"1.0.0"}
    ]);
    let sequence = |oracle: Option<&Path>| {
        write_package(
            &parent,
            &json!({"name":"parent","version":"1.0.0","dependencies":{"old-child":"1"}}),
        );
        write_package(&old, &json!({"name":"old-child","version":"1.0.0"}));
        let mut reports = Vec::new();
        for preview in [true, false] {
            let mut args = vec!["update", "parent", "--json"];
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["changed"], 1, "{report}");
            assert_eq!(report["added"], 1, "{report}");
            assert_eq!(report["removed"], 1, "{report}");
            assert_eq!(report["add"][0]["name"], "new-child");
            assert_eq!(report["remove"][0]["name"], "old-child");
            assert_eq!(old.exists(), preview);
            assert_eq!(new.exists(), !preview);
            assert_eq!(version(&parent), if preview { "1.0.0" } else { "2.0.0" });
            reports.push(report);
        }
        reports
    };
    let actual = sequence(None);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        fs::remove_dir_all(root.join("prefix")).unwrap();
        assert_eq!(actual, sequence(Some(Path::new(&oracle))));
    }
}

#[test]
fn current_global_parent_refreshes_default_tag_only_for_bare_names() {
    let packages = json!({
        "registry":[
            {"name":"abbrev","version":"1.1.1"},
            {"name":"abbrev","version":"2.0.0"}
        ],
        "distTags":{"abbrev":{"next":"2.0.0"}}
    });
    let check = |oracle: Option<&Path>| {
        for (spec, expected) in [("abbrev", "2.0.0"), ("abbrev@latest", "1.1.1")] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let args = ["install", spec, "--tag", "next"];
            let out = invoke(root, &packages, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(version(&modules(root).join("abbrev")), expected);
        }
    };
    check(None);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        check(Some(Path::new(&oracle)));
    }
}

#[test]
fn current_global_parent_refreshes_an_explicit_registry_alias() {
    let root = tempfile::tempdir().unwrap();
    let path = modules(root.path()).join("short");
    let registry = json!([
        {"name":"abbrev","version":"1.1.1"},
        {"name":"abbrev","version":"1.0.0"}
    ]);
    let sequence = |oracle: Option<&Path>| {
        let mut reports = Vec::new();
        for (spec, expected) in [
            ("short@npm:abbrev@1.0.0", "1.0.0"),
            ("short@npm:abbrev@1.1.1", "1.1.1"),
        ] {
            let args = ["install", spec, "--json"];
            let out = invoke(root.path(), &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(version(&path), expected);
            let manifest = fs::read(path.join("package.json")).unwrap();
            let pkg: Value = serde_json::from_slice(&manifest).unwrap();
            assert_eq!(pkg["name"], "abbrev");
            assert!(!modules(root.path()).join("abbrev").exists());
            reports.push(report);
        }
        reports
    };
    let actual = sequence(None);
    let args = ["install", "short@npm:other@1.0.0"];
    let out = run(root.path(), &registry, &args, true);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("EEXIST"));
    assert_eq!(version(&path), "1.1.1");
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        fs::remove_dir_all(root.path().join("prefix")).unwrap();
        assert_eq!(actual, sequence(Some(Path::new(&oracle))));
    }
}

#[cfg(unix)]
#[test]
fn current_global_parent_refreshes_nested_executables_with_their_subtree() {
    let exercise = |oracle: Option<&Path>| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let parent = modules(root).join("runner");
        let nested = parent.join("node_modules");
        let child = nested.join("tool");
        let bin = nested.join(".bin");
        let current = json!({"name":"runner","version":"1.0.0","dependencies":{"tool":"1"}});
        let old = json!({"name":"tool","version":"1.0.0","bin":{"before":"bin.js"}});
        let next = json!({"name":"tool","version":"1.1.0","bin":{"after":"bin.js"}});
        write_package(&parent, &current);
        write_package(&child, &old);
        fs::create_dir(&bin).unwrap();
        std::os::unix::fs::symlink("../tool/bin.js", bin.join("before")).unwrap();
        let packages = json!([current, next]);
        let preview = invoke(root, &packages, &["update", "--dry-run"], true, oracle);
        assert!(preview.status.success(), "{preview:?}");
        assert!(bin.join("before").is_symlink());
        assert!(!bin.join("after").is_symlink());
        assert_eq!(version(&child), "1.0.0");
        let update = invoke(root, &packages, &["update"], true, oracle);
        assert!(update.status.success(), "{update:?}");
        assert_eq!(version(&child), "1.1.0");
        assert!(bin.join("before").symlink_metadata().is_err());
        let link = fs::read_link(bin.join("after")).unwrap();
        assert_eq!(link, Path::new("../tool/bin.js"));
        assert!(bin.join("after").is_file());
        tmp
    };
    let actual = exercise(None);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let expected = exercise(Some(Path::new(&oracle)));
        compare_prefix(
            &actual.path().join("prefix"),
            &expected.path().join("prefix"),
        );
    }
}

#[test]
fn current_global_parent_refreshes_each_requested_slot_once() {
    let packages = json!([
        {"name":"abbrev","version":"1.1.1"},
        {"name":"abbrev","version":"1.0.0"}
    ]);
    let check = |oracle: Option<&Path>| {
        for (first, second, expected) in [
            ("abbrev", "abbrev", "1.1.1"),
            ("abbrev@1.0.0", "abbrev@*", "1.0.0"),
            ("abbrev@1.1.1", "abbrev@1.0.0", "1.0.0"),
            ("abbrev@latest", "abbrev@1.0.0", "1.1.1"),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            fs::create_dir_all(modules(root)).unwrap();
            let path = modules(root).join("abbrev");
            for dry in [true, false] {
                let mut args = vec!["install", first, second, "--json"];
                if dry {
                    args.push("--dry-run");
                }
                let out = invoke(root, &packages, &args, true, oracle);
                assert!(out.status.success(), "{args:?} {out:?}");
                let report: Value = serde_json::from_slice(&out.stdout).unwrap();
                assert_eq!(report["added"], 1, "{args:?} {report}");
                assert_eq!(report["changed"], 0, "{args:?} {report}");
                assert_eq!(report["add"][0]["version"], expected, "{args:?}");
                if dry {
                    assert!(!path.exists());
                } else {
                    assert_eq!(version(&path), expected);
                }
            }
        }
    };
    check(None);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        check(Some(Path::new(&oracle)));
    }
}

#[cfg(unix)]
#[test]
fn current_global_parent_refreshes_a_removed_project_executable() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let target = modules(root).join("local-example");
    let executable = prefix.join("bin/probe");
    let manifest = json!({
        "name":"local-example","version":"1.0.0","bin":{"probe":"bin.js"}
    });
    let exercise = |oracle: Option<&Path>| {
        write_package(root, &manifest);
        fs::create_dir_all(modules(root)).unwrap();
        let mut reports = Vec::new();
        for (index, dry) in [true, false, true, false, true, false, false]
            .into_iter()
            .enumerate()
        {
            if index == 4 {
                fs::remove_file(&executable).unwrap();
            }
            let mut args = vec!["install", "--json", "--offline"];
            if dry {
                args.push("--dry-run");
            }
            let out = invoke(root, &json!([]), &args, true, oracle);
            assert!(out.status.success(), "{index}: {out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(target.is_symlink(), index != 0);
            assert_eq!(executable.is_symlink(), !matches!(index, 0 | 4));
            reports.push((
                report,
                out.stderr,
                fs::read_link(&target).ok(),
                fs::read_link(&executable).ok(),
            ));
        }
        assert_eq!(target.canonicalize().unwrap(), root.canonicalize().unwrap());
        let source = root.join("bin.js").canonicalize().unwrap();
        assert_eq!(executable.canonicalize().unwrap(), source);
        reports
    };
    let actual = exercise(None);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        fs::remove_dir_all(&prefix).unwrap();
        fs::remove_file(root.join("bin.js")).unwrap();
        let expected = exercise(Some(Path::new(&oracle)));
        for (index, pair) in actual.iter().zip(&expected).enumerate() {
            assert_eq!(pair.0, pair.1, "global link step {index}");
        }
    }
}

#[test]
fn current_global_parent_refreshes_a_wholly_missing_dependency_branch() {
    for (conflict, named) in [(false, true), (false, false), (true, true), (true, false)] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let parent = modules(root).join("outer");
        let nested = parent.join("node_modules");
        let mut outer = json!({"name":"outer","version":"1.0.0","dependencies":{"once":"1"}});
        if conflict {
            outer["dependencies"]["wrappy"] = json!("2");
        }
        let registry = json!([outer,{"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}},{"name":"wrappy","version":"1.0.2"},{"name":"wrappy","version":"2.0.0"}]);
        let exercise = |oracle: Option<&Path>| {
            write_package(&parent, &outer);
            fs::write(parent.join("local"), "local edit").unwrap();
            let mut reports = Vec::new();
            for preview in [true, false] {
                let mut args = vec!["update", "--json", "--long"];
                if named {
                    args.push("outer");
                }
                if preview {
                    args.push("--dry-run");
                }
                let out = invoke(root, &registry, &args, true, oracle);
                assert!(out.status.success(), "{out:?}");
                let report: Value = serde_json::from_slice(&out.stdout).unwrap();
                assert_eq!(report["added"], if conflict { 3 } else { 2 }, "{report}");
                assert_eq!(report["changed"], 1, "{report}");
                assert_eq!(report["change"][0]["to"]["name"], "outer");
                assert_eq!(report["add"][0]["name"], "wrappy");
                assert_eq!(report["add"][1]["name"], "once");
                reports.push(report);
                assert_eq!(parent.join("local").exists(), preview);
                assert_eq!(nested.exists(), !preview);
            }
            assert_eq!(version(&nested.join("once")), "1.4.0");
            if conflict {
                assert_eq!(version(&nested.join("wrappy")), "2.0.0");
                assert_eq!(version(&nested.join("once/node_modules/wrappy")), "1.0.2");
            } else {
                assert_eq!(version(&nested.join("wrappy")), "1.0.2");
                assert!(!nested.join("once/node_modules").exists());
            }
            reports
        };
        let actual = exercise(None);
        if let Some(script) = std::env::var_os("MODPKG_NPM_ORACLE") {
            fs::remove_dir_all(root.join("prefix")).unwrap();
            assert_eq!(actual, exercise(Some(Path::new(&script))));
        }
    }
}

#[test]
fn current_global_parent_refreshes_missing_branch_but_keeps_satisfying_sibling() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let outer = json!({"name":"outer","version":"1.0.0","dependencies":{"once":"1","keep":"1"}});
    let sibling = json!({"name":"keep","version":"1.0.0"});
    let registry = json!([outer,sibling,{"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}},{"name":"wrappy","version":"1.0.2"},{"name":"keep","version":"1.1.0"}]);
    let exercise = |oracle: Option<&Path>| {
        let parent = modules(root).join("outer");
        let nested = parent.join("node_modules");
        let keep = nested.join("keep");
        write_package(&parent, &outer);
        write_package(&keep, &sibling);
        fs::write(parent.join("local"), "parent").unwrap();
        fs::write(keep.join("local"), "keep").unwrap();
        let mut reports = Vec::new();
        for preview in [true, false] {
            let mut args = vec!["update", "outer", "--json", "--long"];
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["added"], 2, "{report}");
            assert_eq!(report["changed"], 1, "{report}");
            assert_eq!(report["removed"], 0, "{report}");
            assert_eq!(version(&keep), "1.0.0");
            assert_eq!(fs::read_to_string(keep.join("local")).unwrap(), "keep");
            assert_eq!(parent.join("local").exists(), preview);
            assert_eq!(nested.join("once").exists(), !preview);
            assert_eq!(nested.join("wrappy").exists(), !preview);
            reports.push(report);
        }
        reports
    };
    let actual = exercise(None);
    if let Some(script) = std::env::var_os("MODPKG_NPM_ORACLE") {
        fs::remove_dir_all(root.join("prefix")).unwrap();
        assert_eq!(actual, exercise(Some(Path::new(&script))));
    }
}

#[test]
fn current_global_parent_refreshes_missing_branch_beside_hoisted_siblings() {
    hoisted_sibling_update(HoistedRepair::Direct);
}

#[test]
fn current_global_parent_refreshes_a_partially_installed_hoisted_branch() {
    hoisted_sibling_update(HoistedRepair::Both);
}

#[test]
fn current_global_parent_refreshes_only_missing_transitive_dependency() {
    hoisted_sibling_update(HoistedRepair::Transitive);
}

#[test]
fn current_global_parent_refreshes_multiple_missing_transitive_dependencies() {
    hoisted_sibling_update(HoistedRepair::Multiple);
}

#[test]
fn current_global_parent_refreshes_missing_transitive_chain() {
    hoisted_sibling_update(HoistedRepair::Chain);
}

enum HoistedRepair {
    Chain,
    Multiple,
    Direct,
    Both,
    Transitive,
}

fn hoisted_sibling_update(repair: HoistedRepair) {
    let missing = !matches!(repair, HoistedRepair::Direct);
    let direct = matches!(repair, HoistedRepair::Direct | HoistedRepair::Both);
    let multiple = matches!(repair, HoistedRepair::Multiple);
    let chain = matches!(repair, HoistedRepair::Chain);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let mut outer = json!({"name":"outer","version":"1.0.0","dependencies":{"keep":"1"}});
    if direct {
        outer["dependencies"]["once"] = json!("1");
    }
    let mut keep = json!({"name":"keep","version":"1.0.0","dependencies":{"util":"^1.0.0"}});
    if multiple {
        keep["dependencies"]["wrappy"] = json!("1");
    }
    let util = json!({"name":"util","version":"1.0.0"});
    let mut latest = json!({"name":"util","version":"1.1.0"});
    if chain {
        latest["dependencies"] = json!({"alpha":"1"});
    }
    let registry = json!([
        outer, keep, latest, util, {"name":"alpha","version":"1.0.0"},
        {"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}},
        {"name":"wrappy","version":"1.0.2"}
    ]);
    let seed = |base: &Path| {
        let parent = modules(base).join("outer");
        let nested = parent.join("node_modules");
        for (dir, pkg) in [
            (parent, &outer),
            (nested.join("keep"), &keep),
            (nested.join("util"), &util),
        ] {
            if missing && pkg["name"] == "util" {
                continue;
            }
            write_package(&dir, pkg);
            fs::write(dir.join("local"), pkg["name"].as_str().unwrap()).unwrap();
        }
    };
    let untouched = root.join("untouched");
    seed(&untouched);
    let exercise = |oracle: Option<&Path>| {
        seed(root);
        let parent = modules(root).join("outer");
        let nested = parent.join("node_modules");
        let mut reports = Vec::new();
        for preview in [true, false] {
            let mut args = vec!["update", "outer", "--json", "--long"];
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            let count = match repair {
                HoistedRepair::Direct | HoistedRepair::Multiple | HoistedRepair::Chain => 2,
                HoistedRepair::Both => 3,
                HoistedRepair::Transitive => 1,
            };
            assert_eq!(report["added"], count, "{report}");
            if multiple {
                assert_eq!(report["add"][0]["name"], "wrappy");
            } else if chain {
                // npm pops the dependency before the package that requested
                // it, even when the dependency sorts first alphabetically.
                assert_eq!(report["add"][0]["name"], "alpha");
            }
            if missing {
                assert_eq!(
                    report["add"][usize::from(direct || multiple || chain)]["name"],
                    "util"
                );
            }
            assert_eq!(report["changed"], 1, "{report}");
            assert_eq!(report["removed"], 0, "{report}");
            assert_eq!(report["change"][0]["to"]["name"], "outer");
            reports.push(report);
            if preview {
                compare_prefix(&prefix, &untouched.join("prefix"));
            }
        }
        assert!(!parent.join("local").exists());
        for name in ["keep", "util"] {
            let path = nested.join(name);
            if missing && name == "util" {
                assert_eq!(version(&path), "1.1.0");
                assert!(!path.join("local").exists());
                continue;
            }
            assert_eq!(version(&path), "1.0.0");
            assert_eq!(fs::read_to_string(path.join("local")).unwrap(), name);
            assert!(!path.join("node_modules").exists());
        }
        if direct {
            assert_eq!(version(&nested.join("once")), "1.4.0");
        } else {
            assert!(!nested.join("once").exists());
        }
        if chain {
            assert_eq!(version(&nested.join("alpha")), "1.0.0");
            assert!(!nested.join("util/node_modules").exists());
        }
        if direct || multiple {
            assert_eq!(version(&nested.join("wrappy")), "1.0.2");
        } else {
            assert!(!nested.join("wrappy").exists());
        }
        reports
    };
    let actual = exercise(None);
    if let Some(script) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let saved = root.join("mod-prefix");
        fs::rename(&prefix, &saved).unwrap();
        assert_eq!(actual, exercise(Some(Path::new(&script))));
        compare_prefix(&saved, &prefix);
    }
}

#[test]
fn current_global_parent_refreshes_missing_conflict_and_keeps_nested_version() {
    nested_conflict_update(Layout::MissingDirect, Offer::Current, Update::NamedIgnored);
}

#[test]
fn current_global_parent_refreshes_missing_conflict_and_keeps_older_nested_version() {
    nested_conflict_update(Layout::MissingDirect, Offer::Private, Update::NamedIgnored);
}

#[test]
fn current_global_parent_restores_a_direct_conflict_beside_an_older_nested_owner() {
    nested_conflict_update(Layout::MissingDirect, Offer::Both, Update::NamedIgnored);
}

#[test]
fn current_global_parent_refreshes_only_the_missing_conflicting_child() {
    nested_conflict_update(Layout::MissingPrivate, Offer::Current, Update::NamedIgnored);
}

#[test]
fn current_global_parent_restores_a_missing_child_below_an_older_owner() {
    nested_conflict_update(Layout::MissingPrivate, Offer::Owner, Update::NamedIgnored);
}

#[test]
fn current_global_parent_repairs_a_direct_leaf_and_fills_a_separate_nested_conflict() {
    nested_conflict_update(Layout::InvalidTool, Offer::Current, Update::NamedIgnored);
}

#[test]
fn named_update_combines_an_invalid_leaf_and_private_conflict_with_scripts_enabled() {
    nested_conflict_update(Layout::InvalidTool, Offer::Current, Update::Named);
}

#[test]
fn named_update_checks_the_invalid_leaf_and_private_conflict_before_publication() {
    nested_conflict_update(
        Layout::InvalidTool,
        Offer::Current,
        Update::RejectNamed(Hook::Tool),
    );
}

#[test]
fn named_update_checks_both_archives_for_an_invalid_leaf_and_private_conflict() {
    nested_conflict_update(
        Layout::InvalidTool,
        Offer::Current,
        Update::RejectNamed(Hook::Private),
    );
}

#[test]
fn update_all_combines_an_invalid_leaf_and_private_conflict_with_scripts_enabled() {
    nested_conflict_update(Layout::InvalidTool, Offer::Current, Update::All);
}

#[test]
fn named_update_preserves_an_older_owner_of_an_invalid_leaf_and_private_conflict() {
    nested_conflict_update(Layout::InvalidTool, Offer::Owner, Update::Named);
}

#[test]
fn named_update_repairs_an_invalid_leaf_and_private_conflict_below_a_scoped_owner() {
    scoped_conflict_update(Layout::InvalidTool, Offer::Current, Update::Named);
}

#[test]
fn named_update_repairs_an_invalid_leaf_and_private_conflict_on_a_scoped_child() {
    scoped_child_update(Layout::InvalidTool, Offer::Current, Update::Named);
}

#[test]
fn named_update_repairs_an_invalid_leaf_and_private_conflict_in_one_scope() {
    shared_scope_update(Layout::InvalidTool, Offer::Current, Update::Named);
}

#[test]
fn named_update_repairs_an_invalid_leaf_and_private_conflict_in_two_scopes() {
    separate_scope_update(Layout::InvalidTool, Offer::Current, Update::Named);
}

#[test]
fn named_update_checks_the_private_archive_for_an_invalid_leaf_and_private_conflict_in_two_scopes()
{
    separate_scope_update(
        Layout::InvalidTool,
        Offer::Current,
        Update::RejectNamed(Hook::Private),
    );
}

#[test]
fn current_global_parent_preserves_two_older_nested_leaves_on_direct_repair() {
    nested_conflict_update(Layout::TwoPrivate, Offer::Private, Update::NamedIgnored);
}

#[test]
fn current_global_parent_preserves_a_nested_leaf_alongside_a_shared_request() {
    nested_conflict_update(Layout::SharedOther, Offer::Private, Update::NamedIgnored);
}

#[test]
fn named_update_attaches_a_private_leaf_with_scripts_enabled() {
    nested_conflict_update(Layout::MissingPrivate, Offer::Current, Update::Named);
}

#[test]
fn named_update_checks_a_private_leaf_for_an_unexpected_install_hook() {
    nested_conflict_update(
        Layout::MissingPrivate,
        Offer::Current,
        Update::RejectNamed(Hook::Private),
    );
}

#[test]
fn named_update_attaches_a_leaf_in_an_empty_private_directory_with_scripts_enabled() {
    nested_conflict_update(Layout::Empty, Offer::Current, Update::Named);
}

#[test]
fn named_update_attaches_a_leaf_in_an_empty_private_directory_with_scripts_disabled() {
    nested_conflict_update(Layout::Empty, Offer::Current, Update::NamedIgnored);
}

#[test]
fn named_update_attaches_a_private_leaf_below_an_older_owner_with_scripts_enabled() {
    nested_conflict_update(Layout::MissingPrivate, Offer::Owner, Update::Named);
}

#[test]
fn update_all_replaces_a_tree_missing_a_private_leaf_with_scripts_enabled() {
    nested_conflict_update(Layout::MissingPrivate, Offer::Current, Update::All);
}

#[test]
fn update_all_replaces_a_tree_missing_a_private_leaf_with_scripts_disabled() {
    nested_conflict_update(Layout::MissingPrivate, Offer::Current, Update::AllIgnored);
}

#[test]
fn update_all_rejects_a_hidden_install_hook_in_a_private_leaf() {
    nested_conflict_update(
        Layout::MissingPrivate,
        Offer::Current,
        Update::RejectAll(Hook::Private),
    );
}

#[test]
fn named_update_keeps_a_private_sibling_when_adding_a_leaf_with_scripts_enabled() {
    nested_conflict_update(Layout::Sibling, Offer::Current, Update::Named);
}

#[test]
fn named_update_keeps_a_private_sibling_when_a_hidden_hook_aborts_the_repair() {
    nested_conflict_update(
        Layout::Sibling,
        Offer::Current,
        Update::RejectNamed(Hook::Private),
    );
}

#[test]
fn named_update_adds_two_private_leaves_with_scripts_enabled() {
    nested_conflict_update(Layout::MissingPair, Offer::Current, Update::Named);
}

#[test]
fn named_update_checks_both_of_two_private_leaves_before_publication() {
    nested_conflict_update(
        Layout::MissingPair,
        Offer::Current,
        Update::RejectNamed(Hook::Other),
    );
}

#[test]
fn update_all_upgrades_the_owner_of_a_missing_private_leaf() {
    nested_conflict_update(Layout::MissingPrivate, Offer::Owner, Update::All);
}

#[test]
fn update_all_checks_the_new_owner_of_a_missing_private_leaf_for_hidden_hooks() {
    nested_conflict_update(
        Layout::MissingPrivate,
        Offer::Owner,
        Update::RejectAll(Hook::Owner),
    );
}

#[test]
fn update_all_restores_two_private_requests_below_the_same_owner() {
    nested_conflict_update(Layout::MissingPair, Offer::Current, Update::All);
}

#[test]
fn update_all_refreshes_an_installed_sibling_of_two_private_requests() {
    nested_conflict_update(Layout::Sibling, Offer::Current, Update::All);
}

#[test]
fn update_all_checks_the_installed_sibling_offer_of_two_private_requests_for_hooks() {
    nested_conflict_update(
        Layout::Sibling,
        Offer::Current,
        Update::RejectAll(Hook::Other),
    );
}

#[test]
fn named_update_preserves_a_complete_private_subtree_with_scripts_enabled() {
    nested_conflict_update(Layout::Complete, Offer::Current, Update::Named);
}

#[test]
fn update_all_refreshes_a_complete_private_subtree_with_scripts_enabled() {
    nested_conflict_update(Layout::Complete, Offer::Current, Update::All);
}

#[test]
fn update_all_checks_a_complete_private_subtree_for_hidden_hooks() {
    nested_conflict_update(
        Layout::Complete,
        Offer::Current,
        Update::RejectAll(Hook::Private),
    );
}

#[test]
fn named_update_preserves_a_complete_private_subtree_with_scripts_disabled() {
    nested_conflict_update(Layout::Complete, Offer::Current, Update::NamedIgnored);
}

#[test]
fn update_all_refreshes_a_complete_private_subtree_with_scripts_disabled() {
    nested_conflict_update(Layout::Complete, Offer::Current, Update::AllIgnored);
}

#[test]
fn named_update_keeps_the_older_owner_of_a_complete_private_subtree() {
    nested_conflict_update(Layout::Complete, Offer::Owner, Update::Named);
}

#[test]
fn update_all_upgrades_the_older_owner_of_a_complete_private_subtree() {
    nested_conflict_update(Layout::Complete, Offer::Owner, Update::All);
}

#[test]
fn update_all_checks_the_older_owner_of_a_complete_private_subtree_for_hidden_hooks() {
    nested_conflict_update(
        Layout::Complete,
        Offer::Owner,
        Update::RejectAll(Hook::Owner),
    );
}

#[test]
fn named_update_restores_a_direct_version_beside_a_private_copy_with_scripts_enabled() {
    nested_conflict_update(Layout::MissingDirect, Offer::Current, Update::Named);
}

#[test]
fn named_update_restores_a_direct_version_beside_a_private_copy_below_an_older_owner() {
    nested_conflict_update(Layout::MissingDirect, Offer::Owner, Update::Named);
}

#[test]
fn named_update_checks_a_direct_version_beside_a_private_copy_for_hidden_hooks() {
    nested_conflict_update(
        Layout::MissingDirect,
        Offer::Current,
        Update::RejectNamed(Hook::Direct),
    );
}

#[test]
fn update_all_restores_a_direct_version_beside_a_private_copy_and_refreshes_both_owners() {
    nested_conflict_update(Layout::MissingDirect, Offer::Current, Update::All);
}

#[test]
fn named_update_restores_a_direct_version_beside_an_older_private_copy() {
    nested_conflict_update(Layout::MissingDirect, Offer::Private, Update::Named);
}

#[test]
fn update_all_restores_a_direct_version_beside_an_older_private_copy() {
    nested_conflict_update(Layout::MissingDirect, Offer::Private, Update::All);
}

#[test]
fn update_all_checks_the_offer_for_an_older_private_copy_before_restoring_a_direct_version() {
    nested_conflict_update(
        Layout::MissingDirect,
        Offer::Private,
        Update::RejectAll(Hook::Private),
    );
}

#[test]
fn update_all_restores_a_missing_direct_version_and_upgrades_the_private_owner() {
    nested_conflict_update(Layout::MissingDirect, Offer::Owner, Update::All);
}

#[test]
fn update_all_checks_the_private_owner_offer_before_restoring_a_missing_direct_version() {
    nested_conflict_update(
        Layout::MissingDirect,
        Offer::Owner,
        Update::RejectAll(Hook::Owner),
    );
}

#[test]
fn update_all_restores_a_missing_direct_version_and_upgrades_both_private_packages() {
    nested_conflict_update(Layout::MissingDirect, Offer::Both, Update::All);
}

#[test]
fn named_update_restores_a_missing_direct_version_and_keeps_both_private_packages() {
    nested_conflict_update(Layout::MissingDirect, Offer::Both, Update::Named);
}

#[test]
fn named_update_replaces_an_invalid_direct_version_beside_a_private_copy() {
    nested_conflict_update(Layout::InvalidDirect, Offer::Current, Update::Named);
}

#[test]
fn named_update_checks_an_invalid_direct_version_beside_a_private_copy_for_hooks() {
    nested_conflict_update(
        Layout::InvalidDirect,
        Offer::Current,
        Update::RejectNamed(Hook::Direct),
    );
}

#[test]
fn update_all_replaces_an_invalid_direct_version_beside_a_private_copy() {
    nested_conflict_update(Layout::InvalidDirect, Offer::Current, Update::All);
}

#[test]
fn named_update_preserves_an_older_private_version_with_scripts_enabled() {
    nested_conflict_update(Layout::Complete, Offer::Private, Update::Named);
}

#[test]
fn update_all_replaces_an_older_private_version_with_scripts_enabled() {
    nested_conflict_update(Layout::Complete, Offer::Private, Update::All);
}

#[test]
fn update_all_checks_the_offer_for_an_older_private_version_for_hooks() {
    nested_conflict_update(
        Layout::Complete,
        Offer::Private,
        Update::RejectAll(Hook::Private),
    );
}

#[test]
fn named_update_preserves_a_scoped_private_owner() {
    scoped_conflict_update(Layout::Complete, Offer::Current, Update::Named);
}

#[test]
fn update_all_replaces_a_scoped_private_owner_and_its_child() {
    scoped_conflict_update(Layout::Complete, Offer::Current, Update::All);
}

#[test]
fn update_all_checks_the_child_of_a_scoped_private_owner_for_hooks() {
    scoped_conflict_update(
        Layout::Complete,
        Offer::Current,
        Update::RejectAll(Hook::Private),
    );
}

#[test]
fn named_update_repairs_a_scoped_private_owner() {
    scoped_conflict_update(Layout::MissingPrivate, Offer::Current, Update::Named);
}

#[test]
fn named_update_repairs_an_empty_directory_in_a_scoped_private_owner() {
    scoped_conflict_update(Layout::Empty, Offer::Current, Update::Named);
}

#[test]
fn update_all_repairs_a_scoped_private_owner() {
    scoped_conflict_update(Layout::MissingPrivate, Offer::Current, Update::All);
}

#[test]
fn named_update_rejects_a_hidden_hook_before_repairing_a_scoped_private_owner() {
    scoped_conflict_update(
        Layout::MissingPrivate,
        Offer::Current,
        Update::RejectNamed(Hook::Private),
    );
}

#[test]
fn named_update_preserves_a_scoped_private_owner_and_child_despite_newer_offers() {
    scoped_conflict_update(Layout::Complete, Offer::Both, Update::Named);
}

#[test]
fn update_all_upgrades_a_scoped_private_owner_and_child() {
    scoped_conflict_update(Layout::Complete, Offer::Both, Update::All);
}

#[test]
fn update_all_checks_the_new_offer_for_a_scoped_private_owner_for_hooks() {
    scoped_conflict_update(
        Layout::Complete,
        Offer::Both,
        Update::RejectAll(Hook::Owner),
    );
}

#[test]
fn update_all_checks_the_new_child_offer_of_a_scoped_private_owner_for_hooks() {
    scoped_conflict_update(
        Layout::Complete,
        Offer::Both,
        Update::RejectAll(Hook::Private),
    );
}

#[test]
fn named_update_restores_a_direct_version_beside_a_scoped_private_owner() {
    scoped_conflict_update(Layout::MissingDirect, Offer::Current, Update::Named);
}

#[test]
fn update_all_restores_a_direct_version_beside_a_scoped_private_owner() {
    scoped_conflict_update(Layout::MissingDirect, Offer::Current, Update::All);
}

#[test]
fn named_update_restores_a_direct_version_beside_an_older_scoped_private_owner() {
    scoped_conflict_update(Layout::MissingDirect, Offer::Both, Update::Named);
}

#[test]
fn update_all_restores_a_direct_version_and_upgrades_a_scoped_private_owner_and_child() {
    scoped_conflict_update(Layout::MissingDirect, Offer::Both, Update::All);
}

#[test]
fn update_all_checks_the_child_offer_before_restoring_a_direct_version_beside_a_scoped_private_owner()
 {
    scoped_conflict_update(
        Layout::MissingDirect,
        Offer::Both,
        Update::RejectAll(Hook::Private),
    );
}

#[test]
fn named_update_corrects_an_invalid_direct_version_beside_a_scoped_private_owner() {
    scoped_conflict_update(Layout::InvalidDirect, Offer::Current, Update::Named);
}

#[test]
fn update_all_corrects_an_invalid_direct_version_beside_a_scoped_private_owner() {
    scoped_conflict_update(Layout::InvalidDirect, Offer::Current, Update::All);
}

#[test]
fn named_update_rejects_a_hidden_hook_on_an_invalid_direct_replacement_beside_a_scoped_private_owner()
 {
    scoped_conflict_update(
        Layout::InvalidDirect,
        Offer::Current,
        Update::RejectNamed(Hook::Direct),
    );
}

#[test]
fn named_update_repairs_a_scoped_private_owner_without_upgrading_it() {
    scoped_conflict_update(Layout::MissingPrivate, Offer::Owner, Update::Named);
}

#[test]
fn update_all_repairs_and_upgrades_a_scoped_private_owner() {
    scoped_conflict_update(Layout::MissingPrivate, Offer::Owner, Update::All);
}

#[test]
fn update_all_checks_the_new_offer_before_repairing_a_scoped_private_owner() {
    scoped_conflict_update(
        Layout::MissingPrivate,
        Offer::Owner,
        Update::RejectAll(Hook::Owner),
    );
}

#[test]
fn named_update_checks_the_child_before_repairing_an_older_scoped_private_owner() {
    scoped_conflict_update(
        Layout::MissingPrivate,
        Offer::Owner,
        Update::RejectNamed(Hook::Private),
    );
}

#[test]
fn named_update_repairs_two_private_requests_below_a_scoped_private_owner() {
    scoped_conflict_update(Layout::MissingPair, Offer::Current, Update::Named);
}

#[test]
fn update_all_repairs_two_private_requests_below_a_scoped_private_owner() {
    scoped_conflict_update(Layout::MissingPair, Offer::Current, Update::All);
}

#[test]
fn named_update_preserves_an_edited_sibling_below_a_scoped_private_owner() {
    scoped_conflict_update(Layout::Sibling, Offer::Current, Update::Named);
}

#[test]
fn named_update_checks_both_child_archives_of_a_scoped_private_owner() {
    scoped_conflict_update(
        Layout::MissingPair,
        Offer::Current,
        Update::RejectNamed(Hook::Other),
    );
}

#[test]
fn named_update_checks_a_missing_child_beside_an_edited_sibling_of_a_scoped_private_owner() {
    scoped_conflict_update(
        Layout::Sibling,
        Offer::Current,
        Update::RejectNamed(Hook::Private),
    );
}

#[test]
fn update_all_repairs_and_refreshes_private_siblings_below_a_scoped_private_owner() {
    scoped_conflict_update(Layout::Sibling, Offer::Current, Update::All);
}

#[test]
fn update_all_rejects_a_hidden_sibling_hook_below_a_scoped_private_owner() {
    scoped_conflict_update(
        Layout::Sibling,
        Offer::Current,
        Update::RejectAll(Hook::Other),
    );
}

#[test]
fn named_update_preserves_a_scoped_private_child() {
    scoped_child_update(Layout::Complete, Offer::Current, Update::Named);
}

#[test]
fn update_all_refreshes_a_scoped_private_child() {
    scoped_child_update(Layout::Complete, Offer::Current, Update::All);
}

#[test]
fn update_all_rejects_a_hidden_hook_in_a_scoped_private_child() {
    scoped_child_update(
        Layout::Complete,
        Offer::Current,
        Update::RejectAll(Hook::Private),
    );
}

#[test]
fn named_update_keeps_an_older_owner_of_a_scoped_private_child() {
    scoped_child_update(Layout::Complete, Offer::Owner, Update::Named);
}

#[test]
fn update_all_upgrades_the_owner_of_a_scoped_private_child() {
    scoped_child_update(Layout::Complete, Offer::Owner, Update::All);
}

#[test]
fn update_all_checks_the_owner_offer_of_a_scoped_private_child() {
    scoped_child_update(
        Layout::Complete,
        Offer::Owner,
        Update::RejectAll(Hook::Owner),
    );
}

#[test]
fn named_update_attaches_a_missing_scoped_private_child() {
    scoped_child_update(Layout::MissingPrivate, Offer::Current, Update::Named);
}

#[test]
fn named_update_attaches_a_scoped_private_child_to_an_empty_directory() {
    scoped_child_update(Layout::Empty, Offer::Current, Update::Named);
}

#[test]
fn update_all_attaches_a_missing_scoped_private_child() {
    scoped_child_update(Layout::MissingPrivate, Offer::Current, Update::All);
}

#[test]
fn named_update_checks_an_archive_before_attaching_a_scoped_private_child() {
    scoped_child_update(
        Layout::MissingPrivate,
        Offer::Current,
        Update::RejectNamed(Hook::Private),
    );
}

#[test]
fn named_update_restores_a_direct_version_beside_a_scoped_private_child() {
    scoped_child_update(Layout::MissingDirect, Offer::Current, Update::Named);
}

#[test]
fn update_all_restores_a_direct_version_beside_a_scoped_private_child() {
    scoped_child_update(Layout::MissingDirect, Offer::Current, Update::All);
}

#[test]
fn named_update_keeps_an_older_scoped_private_child_when_restoring_a_direct_version() {
    scoped_child_update(Layout::MissingDirect, Offer::Both, Update::Named);
}

#[test]
fn update_all_upgrades_a_scoped_private_child_when_restoring_a_direct_version() {
    scoped_child_update(Layout::MissingDirect, Offer::Both, Update::All);
}

#[test]
fn update_all_rejects_a_hidden_hook_in_the_scoped_private_child_offer() {
    scoped_child_update(
        Layout::MissingDirect,
        Offer::Both,
        Update::RejectAll(Hook::Private),
    );
}

#[test]
fn named_update_replaces_an_invalid_direct_version_beside_a_scoped_private_child() {
    scoped_child_update(Layout::InvalidDirect, Offer::Current, Update::Named);
}

#[test]
fn update_all_replaces_an_invalid_direct_version_beside_a_scoped_private_child() {
    scoped_child_update(Layout::InvalidDirect, Offer::Current, Update::All);
}

#[test]
fn named_update_checks_a_replacement_archive_beside_a_scoped_private_child() {
    scoped_child_update(
        Layout::InvalidDirect,
        Offer::Current,
        Update::RejectNamed(Hook::Direct),
    );
}

#[test]
fn named_update_attaches_a_scoped_private_child_under_the_same_scope() {
    shared_scope_update(Layout::MissingPrivate, Offer::Current, Update::Named);
}

#[test]
fn update_all_attaches_a_scoped_private_child_under_the_same_scope() {
    shared_scope_update(Layout::MissingPrivate, Offer::Current, Update::All);
}

#[test]
fn named_update_rejects_an_archive_hook_on_a_scoped_private_child_under_the_same_scope() {
    shared_scope_update(
        Layout::MissingPrivate,
        Offer::Current,
        Update::RejectNamed(Hook::Private),
    );
}

#[test]
fn named_update_replaces_an_invalid_sibling_beside_a_scoped_private_child_owner() {
    shared_scope_update(Layout::InvalidDirect, Offer::Current, Update::Named);
}

#[test]
fn update_all_replaces_an_invalid_sibling_beside_a_scoped_private_child_owner() {
    shared_scope_update(Layout::InvalidDirect, Offer::Current, Update::All);
}

#[test]
fn named_update_checks_the_replacement_archive_beside_a_scoped_private_child_owner() {
    shared_scope_update(
        Layout::InvalidDirect,
        Offer::Current,
        Update::RejectNamed(Hook::Direct),
    );
}

#[test]
fn named_update_attaches_a_scoped_private_child_under_another_scope() {
    separate_scope_update(Layout::MissingPrivate, Offer::Current, Update::Named);
}

#[test]
fn update_all_attaches_a_scoped_private_child_under_another_scope() {
    separate_scope_update(Layout::MissingPrivate, Offer::Current, Update::All);
}

#[test]
fn named_update_rejects_an_archive_hook_on_a_scoped_private_child_under_another_scope() {
    separate_scope_update(
        Layout::MissingPrivate,
        Offer::Current,
        Update::RejectNamed(Hook::Private),
    );
}

#[test]
fn named_update_replaces_an_invalid_direct_slot_beside_another_scoped_private_child_owner() {
    separate_scope_update(Layout::InvalidDirect, Offer::Current, Update::Named);
}

#[test]
fn update_all_replaces_an_invalid_direct_slot_beside_another_scoped_private_child_owner() {
    separate_scope_update(Layout::InvalidDirect, Offer::Current, Update::All);
}

#[test]
fn named_update_checks_the_replacement_archive_beside_another_scoped_private_child_owner() {
    separate_scope_update(
        Layout::InvalidDirect,
        Offer::Current,
        Update::RejectNamed(Hook::Direct),
    );
}

#[test]
fn named_update_preserves_older_private_offers_while_replacing_an_invalid_direct_slot() {
    nested_conflict_update(Layout::InvalidDirect, Offer::Both, Update::Named);
}

#[test]
fn update_all_refreshes_private_offers_while_replacing_an_invalid_direct_slot() {
    nested_conflict_update(Layout::InvalidDirect, Offer::Both, Update::All);
}

#[test]
fn named_update_checks_private_offers_before_replacing_an_invalid_direct_slot() {
    nested_conflict_update(
        Layout::InvalidDirect,
        Offer::Both,
        Update::RejectNamed(Hook::Private),
    );
}

#[test]
fn named_update_preserves_scoped_private_offers_beside_an_invalid_direct_slot() {
    separate_scope_update(Layout::InvalidDirect, Offer::Both, Update::Named);
}

#[test]
fn update_all_refreshes_scoped_private_offers_beside_an_invalid_direct_slot() {
    separate_scope_update(Layout::InvalidDirect, Offer::Both, Update::All);
}

#[test]
fn update_all_checks_scoped_private_offers_beside_an_invalid_direct_slot() {
    separate_scope_update(
        Layout::InvalidDirect,
        Offer::Both,
        Update::RejectAll(Hook::Owner),
    );
}

// The direct slot is util@2. A private copy satisfies keep's util@1
// request. Each case selects its installed layout independently from
// available registry versions, command arguments and archive-only hooks.
enum Layout {
    MissingDirect,
    MissingPrivate,
    Empty,
    Complete,
    InvalidDirect,
    InvalidTool,
    MissingPair,
    Sibling,
    TwoPrivate,
    SharedOther,
}

enum Offer {
    Current,
    Owner,
    Private,
    Both,
}

enum Update {
    Named,
    NamedIgnored,
    All,
    AllIgnored,
    RejectNamed(Hook),
    RejectAll(Hook),
}

enum Hook {
    Tool,
    Direct,
    Private,
    Owner,
    Other,
}

fn nested_conflict_update(layout: Layout, offer: Offer, update: Update) {
    conflict_under("keep", "util", layout, offer, update);
}

fn scoped_conflict_update(layout: Layout, offer: Offer, update: Update) {
    conflict_under("@scope/keep", "util", layout, offer, update);
}

fn scoped_child_update(layout: Layout, offer: Offer, update: Update) {
    conflict_under("keep", "@scope/util", layout, offer, update);
}

fn shared_scope_update(layout: Layout, offer: Offer, update: Update) {
    conflict_under("@scope/keep", "@scope/util", layout, offer, update);
}

fn separate_scope_update(layout: Layout, offer: Offer, update: Update) {
    conflict_under("@owner/keep", "@lib/util", layout, offer, update);
}

fn conflict_under(owner: &str, child_name: &str, layout: Layout, offer: Offer, update: Update) {
    let all = matches!(
        update,
        Update::All | Update::AllIgnored | Update::RejectAll(_)
    );
    let scripts = !matches!(update, Update::NamedIgnored | Update::AllIgnored);
    let owner_offer = matches!(offer, Offer::Owner | Offer::Both);
    let private_offer = matches!(offer, Offer::Private | Offer::Both);
    let upgrade = all && owner_offer;
    let child_upgrade = all && private_offer;
    let sibling = matches!(layout, Layout::Sibling);
    let both = matches!(layout, Layout::MissingPair);
    let shared = matches!(layout, Layout::SharedOther);
    let paired = sibling || both || shared || matches!(layout, Layout::TwoPrivate);
    let invalid = matches!(layout, Layout::InvalidTool);
    let empty = matches!(layout, Layout::Empty);
    let bad_direct = matches!(layout, Layout::InvalidDirect);
    let complete = bad_direct || matches!(layout, Layout::Complete);
    let has_direct = !matches!(
        layout,
        Layout::MissingDirect | Layout::TwoPrivate | Layout::SharedOther
    );
    let child_path = PathBuf::from("node_modules").join(child_name.split('/').collect::<PathBuf>());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let mut outer =
        json!({"name":"outer","version":"1.0.0","dependencies":{(child_name):"2",(owner):"1"}});
    let mut keep = json!({"name":owner,"version":"1.0.0","dependencies":{(child_name):"1"}});
    let util = json!({"name":child_name,"version":"1.0.0"});
    let direct = json!({"name":child_name,"version":"2.0.0"});
    if invalid {
        outer["dependencies"]["tool"] = json!("1");
    }
    if paired {
        outer["dependencies"]["other"] = json!("2");
        keep["dependencies"]["other"] = if shared { json!("2") } else { json!("1") };
    }
    let mut registry = json!([outer, keep, util, direct]);
    if private_offer && complete {
        registry
            .as_array_mut()
            .unwrap()
            .insert(2, json!({"name":child_name,"version":"1.1.0"}));
    }
    if paired {
        let offer = if both || all { "1.0.0" } else { "1.1.0" };
        registry.as_array_mut().unwrap().extend([
            json!({"name":"other","version":offer}),
            json!({"name":"other","version":"2.0.0"}),
        ]);
    }
    if invalid {
        registry
            .as_array_mut()
            .unwrap()
            .push(json!({"name":"tool","version":"1.0.0"}));
    }
    if owner_offer {
        registry[1]["version"] = json!("1.1.0");
    }
    if private_offer && !complete {
        registry
            .as_array_mut()
            .unwrap()
            .insert(3, json!({"name":child_name,"version":"1.1.0"}));
    }
    let seed = |base: &Path| {
        let parent = modules(base).join("outer");
        let retained = parent
            .join("node_modules")
            .join(owner.split('/').collect::<PathBuf>());
        if invalid {
            let tool = parent.join("node_modules").join("tool");
            write_package(&tool, &json!({"name":"tool","version":"2.0.0"}));
            fs::write(tool.join("local"), "tool").unwrap();
        }
        if paired {
            for (root, version) in [(&parent, "2.0.0"), (&retained, "1.0.0")] {
                if (shared || both) && version == "1.0.0" {
                    continue;
                }
                let other = root.join("node_modules").join("other");
                write_package(&other, &json!({"name":"other","version":version}));
                fs::write(other.join("local"), version).unwrap();
            }
        }
        if empty {
            fs::create_dir_all(retained.join("node_modules")).unwrap();
        }
        if complete {
            let private = retained.join(&child_path);
            write_package(&private, &util);
            fs::write(private.join("local"), "private").unwrap();
        }
        let outdated = json!({"name":child_name,"version":"0.9.0"});
        let installed = if has_direct {
            (
                parent.join(&child_path),
                if bad_direct { &outdated } else { &direct },
            )
        } else {
            (retained.join(&child_path), &util)
        };
        for (dir, pkg) in [(parent, &outer), (retained, &keep), installed] {
            write_package(&dir, pkg);
            fs::write(dir.join("local"), pkg["name"].as_str().unwrap()).unwrap();
        }
    };
    let untouched = root.join("untouched");
    seed(&untouched);
    if let Update::RejectNamed(hook) | Update::RejectAll(hook) = update {
        seed(root);
        let selected = match hook {
            Hook::Direct | Hook::Private => {
                // The injector chooses the first package with this name.
                let version = if matches!(hook, Hook::Direct) {
                    "2.0.0"
                } else if private_offer {
                    "1.1.0"
                } else {
                    "1.0.0"
                };
                let offers = registry.as_array_mut().unwrap();
                let selected = offers
                    .iter()
                    .position(|pkg| pkg["name"] == child_name && pkg["version"] == version)
                    .unwrap();
                offers.swap(2, selected);
                child_name
            }
            Hook::Owner => owner,
            Hook::Tool => "tool",
            Hook::Other => "other",
        };
        return reject_unexpected_hook(root, registry, selected, !all);
    }
    if private_offer && !complete && scripts {
        // The registry defaults to tagging its first version, 1.0.0.
        // A satisfying latest would mask the new private offer.
        registry = json!({"registry":registry,"distTags":{(child_name):{"latest":"2.0.0"}}});
    }
    let exercise = |oracle: Option<&Path>| {
        seed(root);
        let parent = modules(root).join("outer");
        let retained = parent
            .join("node_modules")
            .join(owner.split('/').collect::<PathBuf>());
        let child = retained.join(&child_path);
        let entry = json!({"name":"outer","version":"1.0.0","path":parent});
        let mut changes = vec![json!({"from":entry,"to":entry})];
        if invalid {
            let tool = parent.join("node_modules").join("tool");
            changes.push(json!({
                "from":{"name":"tool","version":"2.0.0","path":tool},
                "to":{"name":"tool","version":"1.0.0","path":tool}
            }));
        }
        if bad_direct {
            let path = parent.join(&child_path);
            changes.push(json!({
                "from":{"name":child_name,"version":"0.9.0","path":path},
                "to":{"name":child_name,"version":"2.0.0","path":path}
            }));
        }
        if all {
            let mut direct = if !has_direct || bad_direct {
                vec![]
            } else {
                vec![(child_name, "2.0.0")]
            };
            if paired {
                direct.push(("other", "2.0.0"));
            }
            direct.push((owner, "1.0.0"));
            for (name, version) in direct {
                let entry = json!({"name":name,"version":version,"path":parent.join("node_modules").join(name.split('/').collect::<PathBuf>())});
                let mut target = entry.clone();
                if upgrade && name == owner {
                    target["version"] = json!("1.1.0");
                }
                changes.push(json!({"from":entry,"to":target}));
            }
            if complete || !has_direct {
                let version = if child_upgrade { "1.1.0" } else { "1.0.0" };
                changes.push(json!({
                    "from":{"name":child_name,"version":"1.0.0","path":child},
                    "to":{"name":child_name,"version":version,"path":child}
                }));
            }
            if sibling {
                let location = retained.join("node_modules").join("other");
                let entry = json!({"name":"other","version":"1.0.0","path":location});
                changes.push(json!({"from":entry,"to":entry}));
            }
        }
        // Native changes are emitted by descending direct slot, with
        // each owner's private children immediately after that owner.
        if invalid && all {
            // The invalid tool follows util in descending slot order.
            changes.swap(1, 2);
        }
        let owner_first = all && has_direct && owner > child_name;
        if owner_first {
            changes[1..].rotate_left(1);
        }
        let added = if has_direct {
            json!({"name":child_name,"version":"1.0.0","path":child})
        } else {
            json!({"name":child_name,"version":"2.0.0","path":parent.join(&child_path)})
        };
        let mut additions = if complete { vec![] } else { vec![added] };
        if both {
            let path = retained.join("node_modules").join("other");
            additions.push(json!({"name":"other","version":"1.0.0","path":path}));
        }
        let expected = json!({
            "added":additions.len(), "add":additions, "removed":0, "remove":[],
            "changed":changes.len(), "change":changes, "funding":0, "audited":0
        });
        for preview in [true, false] {
            let mut args = vec!["update", "--json", "--long"];
            if !all {
                args.push("outer");
            }
            if scripts {
                args.push("--ignore-scripts=false");
            }
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            if all && (paired || invalid) && oracle.is_some() && report != expected {
                // npm loads the three direct siblings in any order.
                // The private change stays immediately after its owner,
                // and the ordered list of additions must match exactly.
                let observed = [
                    [1, 2, 3],
                    [1, 3, 2],
                    [2, 1, 3],
                    [2, 3, 1],
                    [3, 1, 2],
                    [3, 2, 1],
                ];
                assert!(
                    observed.iter().any(|order| {
                        let mut alternative = expected.clone();
                        let mut records = vec![changes[0].clone()];
                        for &index in order {
                            records.push(changes[index].clone());
                            if index == 3 && sibling {
                                records.push(changes[4].clone());
                            }
                        }
                        alternative["change"] = Value::Array(records);
                        report == alternative
                    }),
                    "oracle={oracle:?}, preview={preview}, report={report}"
                );
            } else if all && has_direct && oracle.is_some() && report != expected {
                // npm emitted both complete sibling orders for this tree.
                let mut alternate = expected.clone();
                let records = alternate["change"].as_array_mut().unwrap();
                if owner_first {
                    records[1..].rotate_right(1);
                } else {
                    records[1..].rotate_left(1);
                }
                assert_eq!(report, alternate, "oracle={oracle:?}, preview={preview}");
            } else {
                assert_eq!(report, expected, "oracle={oracle:?}, preview={preview}");
            }
            if preview {
                compare_prefix(&prefix, &untouched.join("prefix"));
            }
        }
        assert!(!parent.join("local").exists());
        if paired {
            for (root, expected) in [(&parent, "2.0.0"), (&retained, "1.0.0")] {
                let other = root.join("node_modules/other");
                if shared && expected == "1.0.0" {
                    assert!(!other.exists());
                    continue;
                }
                assert_eq!(version(&other), expected);
                if all || (both && expected == "1.0.0") {
                    assert!(!other.join("local").exists());
                } else {
                    assert_eq!(fs::read_to_string(other.join("local")).unwrap(), expected);
                }
            }
        }
        if invalid {
            let tool = parent.join("node_modules").join("tool");
            assert_eq!(version(&tool), "1.0.0");
            assert!(!tool.join("local").exists());
        }
        assert_eq!(version(&parent.join(&child_path)), "2.0.0");
        assert_eq!(
            version(&child),
            if child_upgrade { "1.1.0" } else { "1.0.0" }
        );
        assert_eq!(version(&retained), if upgrade { "1.1.0" } else { "1.0.0" });
        if all {
            assert!(!retained.join("local").exists());
            assert!(!child.join("local").exists());
            assert!(!parent.join(&child_path).join("local").exists());
            return;
        }
        assert_eq!(fs::read_to_string(retained.join("local")).unwrap(), owner);
        let shared = parent.join(&child_path);
        let (preserved, added) = if has_direct {
            (shared, child)
        } else {
            (child, shared)
        };
        if bad_direct {
            assert!(!preserved.join("local").exists());
        } else {
            assert_eq!(
                fs::read_to_string(preserved.join("local")).unwrap(),
                child_name
            );
        }
        if complete {
            assert_eq!(fs::read_to_string(added.join("local")).unwrap(), "private");
        } else {
            assert!(!added.join("local").exists());
        }
    };
    exercise(None);
    if let Some(script) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let saved = root.join("mod-prefix");
        fs::rename(&prefix, &saved).unwrap();
        exercise(Some(Path::new(&script)));
        compare_prefix(&saved, &prefix);
    }
}

#[test]
fn current_global_parent_refreshes_complete_leaves_at_the_same_version() {
    complete_leaves_update(CompleteUpdate::Plain);
}

#[test]
fn update_all_replaces_complete_script_free_leaves_with_scripts_enabled() {
    complete_leaves_update(CompleteUpdate::ScriptFree);
}

#[test]
fn update_all_replaces_a_shared_script_free_sibling_with_scripts_enabled() {
    complete_leaves_update(CompleteUpdate::Shared { scripts: true });
}

#[test]
fn update_all_replaces_a_script_free_sibling_cycle_with_scripts_enabled() {
    complete_leaves_update(CompleteUpdate::Cycle { scripts: true });
}

#[test]
fn update_all_replaces_a_shared_script_free_sibling_with_scripts_disabled() {
    complete_leaves_update(CompleteUpdate::Shared { scripts: false });
}

#[test]
fn update_all_replaces_a_script_free_sibling_cycle_with_scripts_disabled() {
    complete_leaves_update(CompleteUpdate::Cycle { scripts: false });
}

#[test]
fn update_all_replaces_a_script_free_chain_without_a_direct_request_for_the_leaf() {
    complete_leaves_update(CompleteUpdate::Hoisted);
}

#[test]
fn update_all_replaces_a_script_free_cycle_with_a_single_direct_request() {
    complete_leaves_update(CompleteUpdate::HoistedCycle);
}

#[test]
fn current_global_parent_refreshes_missing_nested_executable_at_the_same_version() {
    complete_leaves_update(CompleteUpdate::Executable);
}

#[test]
fn current_global_parent_refreshes_a_named_missing_nested_executable() {
    complete_leaves_update(CompleteUpdate::Named);
}

#[test]
fn current_global_parent_refreshes_one_named_executable_but_keeps_its_sibling() {
    complete_leaves_update(CompleteUpdate::NamedWithSibling);
}

#[test]
fn current_global_parent_refreshes_a_named_executable_in_an_empty_bin_directory() {
    complete_leaves_update(CompleteUpdate::NamedEmpty);
}

#[test]
fn current_global_parent_refreshes_two_named_executables() {
    complete_leaves_update(CompleteUpdate::Pair);
}

#[test]
fn current_global_parent_refreshes_two_named_executables_in_an_empty_directory() {
    complete_leaves_update(CompleteUpdate::PairEmpty);
}

#[test]
fn current_global_parent_refreshes_two_named_executables_with_multiple_shims() {
    complete_leaves_update(CompleteUpdate::PairMulti);
}

#[test]
fn current_global_parent_refreshes_without_bin_links_for_plain_siblings() {
    complete_leaves_update(CompleteUpdate::NamedNoLinksPlain);
}

#[test]
fn current_global_parent_refreshes_without_bin_links_for_missing_executable() {
    complete_leaves_update(CompleteUpdate::NamedNoLinksTool);
}

#[test]
fn current_global_parent_refreshes_an_existing_owned_command_on_update_all() {
    update_all_existing_command(GlobalCommand::Current);
}

#[test]
fn update_all_preserves_untracked_files_beside_an_owned_command() {
    update_all_existing_command(GlobalCommand::Untracked);
}

#[test]
fn current_global_parent_refreshes_an_upgraded_owned_command_on_update_all() {
    update_all_existing_command(GlobalCommand::Upgrade);
}

#[test]
fn current_global_parent_refreshes_on_update_all_without_links_for_a_plain_leaf() {
    update_all_existing_command(GlobalCommand::PlainNoLinks);
}

#[test]
fn current_global_parent_refreshes_on_update_all_without_links_for_an_owned_command() {
    update_all_existing_command(GlobalCommand::OwnedNoLinks);
}

enum GlobalCommand {
    Current,
    Untracked,
    Upgrade,
    PlainNoLinks,
    OwnedNoLinks,
}

fn update_all_existing_command(case: GlobalCommand) {
    let wanted = if matches!(case, GlobalCommand::Upgrade) {
        "1.1.0"
    } else {
        "1.0.0"
    };
    let untracked = matches!(case, GlobalCommand::Untracked);
    let link = !matches!(
        case,
        GlobalCommand::PlainNoLinks | GlobalCommand::OwnedNoLinks
    );
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let outer = json!({"name":"outer","version":"1.0.0","dependencies":{"tool":"1"}});
    let mut tool = json!({"name":"tool","version":"1.0.0"});
    if !matches!(case, GlobalCommand::PlainNoLinks) {
        tool["bin"] = json!({"tool":"bin.js"});
    }
    let mut registry = json!([outer, tool]);
    registry[1]["version"] = json!(wanted);
    let seed = |base: &Path| {
        let parent = modules(base).join("outer");
        let dir = parent.join("node_modules").join("tool");
        write_package(&parent, &outer);
        write_package(&dir, &tool);
        fs::write(parent.join("local"), "edit").unwrap();
        fs::write(dir.join("local"), "edit").unwrap();
        modpkg_bin_links::BinLinks::default()
            .link(&dir, &tool, false, false, false)
            .unwrap();
        if untracked {
            fs::write(parent.join("node_modules/.bin/local"), "edit").unwrap();
        }
    };
    let untouched = root.join("untouched");
    seed(&untouched);
    let exercise = |oracle: Option<&Path>| {
        seed(root);
        let parent = modules(root).join("outer");
        let child = parent.join("node_modules").join("tool");
        let mut changes = vec![];
        if !untracked {
            for (name, path) in [("outer", &parent), ("tool", &child)] {
                let entry = json!({"name":name,"version":"1.0.0","path":path});
                let mut next = entry.clone();
                if name == "tool" {
                    next["version"] = json!(wanted);
                }
                changes.push(json!({"from":entry,"to":next}));
            }
        }
        let expected = json!({"add":[],"added":0,"remove":[],"removed":0,"change":changes,"changed":changes.len(),"audited":0,"funding":0});
        for preview in [true, false] {
            let mut args = vec!["update", "--long", "--json"];
            if !link {
                args.push("--no-bin-links");
            }
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report, expected, "oracle={oracle:?}, preview={preview}");
            if preview || untracked {
                compare_prefix(&prefix, &untouched.join("prefix"));
            }
        }
        assert_eq!(version(&child), wanted);
        assert_eq!(child.join("local").exists(), untracked);
        assert_eq!(parent.join("local").exists(), untracked);
        assert_eq!(parent.join("node_modules/.bin/tool").is_file(), link);
        assert_eq!(parent.join("node_modules/.bin").exists(), link);
    };
    exercise(None);
    if !untracked && let Some(script) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let saved = root.join("mod-prefix");
        fs::rename(&prefix, &saved).unwrap();
        exercise(Some(Path::new(&script)));
        compare_prefix(&saved, &prefix);
    }
}

enum CompleteUpdate {
    NamedNoLinksPlain,
    NamedNoLinksTool,
    Pair,
    PairEmpty,
    PairMulti,
    NamedEmpty,
    Plain,
    ScriptFree,
    Hoisted,
    HoistedCycle,
    Shared { scripts: bool },
    Cycle { scripts: bool },
    Executable,
    Named,
    NamedWithSibling,
}

fn complete_leaves_update(case: CompleteUpdate) {
    let link = !matches!(
        case,
        CompleteUpdate::NamedNoLinksPlain | CompleteUpdate::NamedNoLinksTool
    );
    let shared = matches!(
        case,
        CompleteUpdate::Shared { .. } | CompleteUpdate::Cycle { .. }
    );
    let hoisted = matches!(case, CompleteUpdate::Hoisted | CompleteUpdate::HoistedCycle);
    let scripts = hoisted
        || matches!(
            case,
            CompleteUpdate::ScriptFree
                | CompleteUpdate::Shared { scripts: true }
                | CompleteUpdate::Cycle { scripts: true }
        );
    let executable = !shared
        && !scripts
        && !matches!(
            case,
            CompleteUpdate::Plain | CompleteUpdate::NamedNoLinksPlain
        );
    let named =
        !shared && !scripts && !matches!(case, CompleteUpdate::Plain | CompleteUpdate::Executable);
    let pair = matches!(
        case,
        CompleteUpdate::Pair | CompleteUpdate::PairEmpty | CompleteUpdate::PairMulti
    );
    let sibling = named && !matches!(case, CompleteUpdate::Named | CompleteUpdate::Pair);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let mut outer = json!({"name":"outer","version":"1.0.0","dependencies":{"tool":"1"}});
    if !named || sibling {
        outer["dependencies"]["keep"] = json!("1");
    }
    let mut keep = json!({"name":"keep","version":"1.0.0"});
    let mut tool = json!({"name":"tool","version":"1.0.0"});
    if hoisted {
        outer["dependencies"] = json!({"keep":"1"});
    }
    if shared || matches!(case, CompleteUpdate::HoistedCycle) {
        tool["dependencies"] = json!({"keep":"1"});
    }
    if hoisted || matches!(case, CompleteUpdate::Cycle { .. }) {
        keep["dependencies"] = json!({"tool":"1"});
    }
    if executable {
        tool["bin"] = json!({"tool":"bin.js"});
    }
    let mut more = json!({"name":"more","version":"1.0.0","bin":{"more":"bin.js"}});
    if pair {
        outer["dependencies"]["more"] = json!("1");
    }
    if matches!(case, CompleteUpdate::PairMulti) {
        more["bin"]["extra"] = json!("bin.js");
    }
    let mut registry = json!([outer, keep, tool]);
    if pair {
        registry.as_array_mut().unwrap().push(more.clone());
    }
    let seed = |base: &Path| {
        let parent = modules(base).join("outer");
        let nested = parent.join("node_modules");
        for (dir, pkg) in [
            (parent, &outer),
            (nested.join("keep"), &keep),
            (nested.join("tool"), &tool),
        ] {
            if named && !sibling && pkg["name"] == "keep" {
                continue;
            }
            write_package(&dir, pkg);
            fs::write(dir.join("local"), "edit").unwrap();
        }
        if pair {
            write_package(&nested.join("more"), &more);
            fs::write(nested.join("more/local"), "edit").unwrap();
        }
        if matches!(case, CompleteUpdate::NamedEmpty | CompleteUpdate::PairEmpty) {
            fs::create_dir(nested.join(".bin")).unwrap();
        }
    };
    let untouched = root.join("untouched");
    seed(&untouched);
    let exercise = |oracle: Option<&Path>| {
        seed(root);
        let parent = modules(root).join("outer");
        let nested = parent.join("node_modules");
        let mut reports = Vec::new();
        for preview in [true, false] {
            let mut args = vec!["update", "--json", "--long"];
            if scripts {
                args.push("--ignore-scripts=false");
            }
            if named {
                args.push("outer");
            }
            if !link {
                args.push("--no-bin-links");
            }
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["added"], 0, "{report}");
            assert_eq!(report["removed"], 0, "{report}");
            assert_eq!(
                report["changed"],
                if !executable && named {
                    1
                } else if named && !pair {
                    2
                } else {
                    3
                },
                "{report}"
            );
            assert_eq!(report["change"][0]["to"]["name"], "outer");
            reports.push(report);
            if preview {
                compare_prefix(&prefix, &untouched.join("prefix"));
            }
        }
        if sibling {
            assert_eq!(
                fs::read_to_string(nested.join("keep/local")).unwrap(),
                "edit"
            );
        } else {
            assert!(!nested.join("keep/local").exists());
        }
        assert!(!parent.join("local").exists());
        assert_eq!(nested.join("tool/local").exists(), named && !executable);
        if !link {
            assert!(!nested.join(".bin").exists());
        }
        if pair {
            assert!(!nested.join("more/local").exists());
            for name in more["bin"].as_object().unwrap().keys() {
                let bin = nested.join(".bin").join(name);
                assert!(bin.is_file());
                #[cfg(unix)]
                assert_eq!(fs::read_link(&bin).unwrap(), Path::new("../more/bin.js"));
                #[cfg(windows)]
                for ext in ["cmd", "ps1"] {
                    assert!(bin.with_extension(ext).is_file());
                }
            }
        }
        if executable && link {
            let bin = nested.join(".bin/tool");
            assert!(bin.is_file());
            #[cfg(unix)]
            assert_eq!(fs::read_link(&bin).unwrap(), Path::new("../tool/bin.js"));
            #[cfg(windows)]
            for ext in ["cmd", "ps1"] {
                assert!(bin.with_extension(ext).is_file());
            }
        }
        reports
    };
    let actual = exercise(None);
    let parent = modules(root).join("outer");
    let change = |name: &str, path: &Path| {
        let entry = json!({"name":name,"version":"1.0.0","path":path});
        json!({"from":entry,"to":entry})
    };
    let mut changes = vec![change("outer", &parent)];
    if executable || !named {
        changes.push(change("tool", &parent.join("node_modules").join("tool")));
    }
    if pair {
        changes.push(change("more", &parent.join("node_modules").join("more")));
    }
    if !named {
        changes.push(change("keep", &parent.join("node_modules").join("keep")));
    }
    let report = json!({
        "added":0,"add":[],"changed":changes.len(),"change":changes,
        "removed":0,"remove":[],"funding":0,"audited":0
    });
    assert_eq!(actual, [report.clone(), report]);
    if let Some(script) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let saved = root.join("mod-prefix");
        fs::rename(&prefix, &saved).unwrap();
        let expected = exercise(Some(Path::new(&script)));
        assert_eq!(actual.len(), expected.len());
        for (mut report, npm) in actual.into_iter().zip(expected) {
            // npm has returned both sibling orders for independent
            // and shared children, a hoisted chain and both cycles.
            // Keep the parent first and compare every field. The native
            // reports already matched the exact order above.
            if (!named || pair) && report != npm {
                report["change"].as_array_mut().unwrap().swap(1, 2);
            }
            assert_eq!(report, npm);
        }
        compare_prefix(&saved, &prefix);
    }
}

#[test]
fn named_binary_refresh_retains_an_executable_with_an_existing_command() {
    owned_commands_update(OwnedCommands::One);
}

#[test]
fn named_binary_refresh_retains_executable_and_plain_siblings_together() {
    owned_commands_update(OwnedCommands::Sibling);
}

#[test]
fn named_binary_refresh_replaces_a_package_missing_one_of_its_two_commands() {
    owned_commands_update(OwnedCommands::Partial);
}

#[test]
fn named_binary_refresh_replaces_only_the_parent_when_all_commands_are_present() {
    owned_commands_update(OwnedCommands::All);
}

#[test]
fn named_binary_refresh_rejects_an_untracked_file_beside_an_existing_command() {
    owned_commands_update(OwnedCommands::Untracked);
}

#[cfg(unix)]
#[test]
fn named_binary_refresh_rejects_a_link_to_a_different_command() {
    owned_commands_update(OwnedCommands::Redirected);
}

enum OwnedCommands {
    One,
    Sibling,
    Partial,
    All,
    Untracked,
    #[cfg(unix)]
    Redirected,
}

#[test]
fn named_binary_refresh_preserves_an_older_executable_beside_a_missing_command() {
    owned_commands_with_newer_offers(OwnedCommands::One, &["tool"]);
}

#[test]
fn named_binary_refresh_preserves_an_older_executable_beside_a_partial_command_set() {
    owned_commands_with_newer_offers(OwnedCommands::Partial, &["tool"]);
}

#[test]
fn named_binary_refresh_preserves_two_older_executables() {
    owned_commands_with_newer_offers(OwnedCommands::All, &["tool", "more"]);
}

fn owned_commands_update(case: OwnedCommands) {
    owned_commands_with_newer_offers(case, &[]);
}

#[test]
fn named_binary_refresh_without_links_keeps_the_other_command() {
    check_owned_commands(OwnedCommands::One, &[], false);
}

#[test]
fn named_binary_refresh_without_links_keeps_the_other_command_and_plain_sibling() {
    check_owned_commands(OwnedCommands::Sibling, &[], false);
}

#[test]
fn named_binary_refresh_without_links_drops_commands_of_the_replaced_owner() {
    check_owned_commands(OwnedCommands::Partial, &[], false);
}

#[test]
fn named_binary_refresh_without_links_keeps_all_complete_commands() {
    check_owned_commands(OwnedCommands::All, &[], false);
}

fn owned_commands_with_newer_offers(case: OwnedCommands, newer: &[&str]) {
    check_owned_commands(case, newer, true);
}

fn check_owned_commands(case: OwnedCommands, newer: &[&str], link: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let mut outer =
        json!({"name":"outer","version":"1.0.0","dependencies":{"tool":"1","more":"1"}});
    let tool = json!({"name":"tool","version":"1.0.0","bin":{"tool":"bin.js"}});
    let mut more = json!({"name":"more","version":"1.0.0","bin":{"more":"bin.js"}});
    if matches!(case, OwnedCommands::Partial) {
        more["bin"]["extra"] = json!("bin.js");
    }
    let keep = json!({"name":"keep","version":"1.0.0"});
    let sibling = !matches!(case, OwnedCommands::One);
    if sibling {
        outer["dependencies"]["keep"] = json!("1");
    }
    let mut registry = json!([outer, tool, more, keep]);
    for pkg in registry.as_array_mut().unwrap() {
        if newer.contains(&pkg["name"].as_str().unwrap()) {
            pkg["version"] = json!("1.1.0");
        }
    }
    let seed = |base: &Path| {
        let parent = modules(base).join("outer");
        let nested = parent.join("node_modules");
        for (dir, pkg) in [
            (parent, &outer),
            (nested.join("tool"), &tool),
            (nested.join("more"), &more),
            (nested.join("keep"), &keep),
        ] {
            if pkg["name"] == "keep" && !sibling {
                continue;
            }
            write_package(&dir, pkg);
            fs::write(dir.join("local"), "edit").unwrap();
        }
        let mut links = modpkg_bin_links::BinLinks::default();
        links
            .link(&nested.join("tool"), &tool, false, false, false)
            .unwrap();
        if matches!(case, OwnedCommands::Partial | OwnedCommands::All) {
            let mut installed = more.clone();
            installed["bin"].as_object_mut().unwrap().remove("extra");
            links
                .link(&nested.join("more"), &installed, false, false, false)
                .unwrap();
        }
        if matches!(case, OwnedCommands::Untracked) {
            fs::write(nested.join(".bin/local"), "edit").unwrap();
        }
        #[cfg(unix)]
        if matches!(case, OwnedCommands::Redirected) {
            let path = nested.join(".bin/tool");
            fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink("../more/bin.js", path).unwrap();
        }
    };
    let untouched = root.join("untouched");
    seed(&untouched);
    let update = matches!(
        case,
        OwnedCommands::One | OwnedCommands::Sibling | OwnedCommands::Partial | OwnedCommands::All
    );
    let all = matches!(case, OwnedCommands::All);
    let exercise = |oracle: Option<&Path>| {
        seed(root);
        let parent = modules(root).join("outer");
        let nested = parent.join("node_modules");
        let change = |name: &str, path: &Path| {
            let entry = json!({"name":name,"version":"1.0.0","path":path});
            json!({"from":entry,"to":entry})
        };
        let mut changes = Vec::new();
        if update {
            changes.push(change("outer", &parent));
            if !all {
                changes.push(change("more", &nested.join("more")));
            }
        }
        let expected = json!({
            "added":0,"add":[],"changed":changes.len(),"change":changes,
            "removed":0,"remove":[],"funding":0,"audited":0
        });
        for preview in [true, false] {
            let mut args = vec!["update", "outer", "--json", "--long"];
            if !link {
                args.push("--no-bin-links");
            }
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report, expected, "oracle={oracle:?}, preview={preview}");
            if preview || !update {
                compare_prefix(&prefix, &untouched.join("prefix"));
            }
        }
        if update {
            assert!(!parent.join("local").exists());
            assert_eq!(
                fs::read_to_string(nested.join("tool/local")).unwrap(),
                "edit"
            );
            if sibling {
                assert_eq!(
                    fs::read_to_string(nested.join("keep/local")).unwrap(),
                    "edit"
                );
            }
            assert!(nested.join(".bin/tool").is_file());
            assert_eq!(nested.join("more/local").exists(), all);
            for name in newer {
                assert_eq!(version(&nested.join(name)), "1.0.0");
            }
            for name in more["bin"].as_object().unwrap().keys() {
                assert_eq!(nested.join(".bin").join(name).is_file(), link || all);
            }
        }
    };
    exercise(None);
    if update && let Some(script) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let saved = root.join("mod-prefix");
        fs::rename(&prefix, &saved).unwrap();
        exercise(Some(Path::new(&script)));
        compare_prefix(&saved, &prefix);
    }
}

#[test]
fn named_binary_refresh_keeps_edits_when_two_commands_collide() {
    let mut conflicts = vec!["tool", "TOOL"];
    if cfg!(windows) {
        conflicts.extend(["tool.cmd", "tool.ps1"]);
    }
    for key in conflicts {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let outer =
            json!({"name":"outer","version":"1.0.0","dependencies":{"tool":"1","more":"1"}});
        let tool = json!({"name":"tool","version":"1.0.0","bin":{"tool":"bin.js"}});
        let more = json!({"name":"more","version":"1.0.0","bin":{(key):"bin.js"}});
        let seed = |base: &Path| {
            let parent = modules(base).join("outer");
            let nested = parent.join("node_modules");
            for (dir, pkg) in [
                (parent, &outer),
                (nested.join("tool"), &tool),
                (nested.join("more"), &more),
            ] {
                write_package(&dir, pkg);
                fs::write(dir.join("local"), "edit").unwrap();
            }
        };
        let untouched = root.join("untouched");
        seed(root);
        seed(&untouched);
        let result = run(
            root,
            &json!([outer, tool, more]),
            &["update", "outer", "--json"],
            true,
        );
        assert!(result.status.success(), "{result:?}");
        let report: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(report["changed"], 0, "{report}");
        compare_prefix(&root.join("prefix"), &untouched.join("prefix"));
    }
}

#[test]
fn same_version_refresh_does_not_discard_untracked_module_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let parent = modules(root).join("outer");
    let nested = parent.join("node_modules");
    let outer = json!({"name":"outer","version":"1.0.0","dependencies":{"keep":"1"}});
    let keep = json!({"name":"keep","version":"1.0.0"});
    write_package(&parent, &outer);
    write_package(&nested.join("keep"), &keep);
    let sentinel = nested.join(".local");
    fs::write(&sentinel, "untouched").unwrap();
    let result = run(root, &json!([outer, keep]), &["update", "--json"], true);
    assert!(result.status.success(), "{result:?}");
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["changed"], 0, "{report}");
    assert_eq!(fs::read_to_string(sentinel).unwrap(), "untouched");
}

#[cfg(unix)]
#[test]
fn named_binary_refresh_keeps_existing_bin_directory_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let parent = modules(root).join("outer");
    let nested = parent.join("node_modules");
    let outer = json!({"name":"outer","version":"1.0.0","dependencies":{"tool":"1"}});
    let tool = json!({"name":"tool","version":"1.0.0","bin":{"tool":"bin.js"}});
    write_package(&parent, &outer);
    write_package(&nested.join("tool"), &tool);
    let original = root.join("bin");
    fs::create_dir(&original).unwrap();
    std::os::unix::fs::symlink(&original, nested.join(".bin")).unwrap();
    let result = run(
        root,
        &json!([outer, tool]),
        &["update", "outer", "--json"],
        true,
    );
    assert!(result.status.success(), "{result:?}");
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["changed"], 0, "{report}");
    assert_eq!(fs::read_link(nested.join(".bin")).unwrap(), original);
    assert!(fs::read_dir(&original).unwrap().next().is_none());
}

#[test]
fn current_global_parent_refreshes_multiple_conflicts_for_one_owner() {
    multiple_conflicts(MissingChildren::OneOwner);
}

#[test]
fn current_global_parent_refreshes_multiple_conflicts_across_owners() {
    multiple_conflicts(MissingChildren::TwoOwners);
}

#[test]
fn current_global_parent_refreshes_a_partial_conflict_but_keeps_an_older_nested_leaf() {
    multiple_conflicts(MissingChildren::Partial);
}

#[test]
fn current_global_parent_refreshes_two_leaves_in_a_partial_conflict() {
    multiple_conflicts(MissingChildren::PartialPair);
}

enum MissingChildren {
    OneOwner,
    TwoOwners,
    Partial,
    PartialPair,
}

fn multiple_conflicts(case: MissingChildren) {
    let shared = matches!(case, MissingChildren::TwoOwners);
    let partial = matches!(
        case,
        MissingChildren::Partial | MissingChildren::PartialPair
    );
    let pair = matches!(case, MissingChildren::PartialPair);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let outer = json!({"name":"outer","version":"1.0.0","dependencies":{
        "keep":"1","another":"1","util":"2","wrappy":"2","untouched":"1"
    }});
    let mut another = json!({"name":"another","version":"1.0.0"});
    if shared {
        another["dependencies"] = json!({"util":"1"});
    }
    let mut direct = [
        json!({"name":"keep","version":"1.0.0","dependencies":{"util":"1","wrappy":"1"}}),
        another,
        json!({"name":"util","version":"2.0.0"}),
        json!({"name":"wrappy","version":"2.0.0"}),
        json!({"name":"untouched","version":"1.0.0"}),
    ];
    let mut registry = vec![
        outer.clone(),
        json!({"name":"util","version":"1.0.0"}),
        json!({"name":"wrappy","version":"1.0.0"}),
    ];
    if partial {
        registry.push(json!({"name":"util","version":"1.1.0"}));
    }
    if pair {
        direct[0]["dependencies"]["another"] = json!("2");
        registry.push(json!({"name":"another","version":"2.0.0"}));
    }
    registry.extend(direct.iter().cloned());
    let registry = Value::Array(registry);
    let seed = |base: &Path| {
        let parent = modules(base).join("outer");
        write_package(&parent, &outer);
        fs::write(parent.join("local"), "outer").unwrap();
        for pkg in &direct {
            let name = pkg["name"].as_str().unwrap();
            let dir = parent.join("node_modules").join(name);
            write_package(&dir, pkg);
            fs::write(dir.join("local"), name).unwrap();
        }
        if partial {
            let child = parent.join("node_modules/keep/node_modules/util");
            write_package(&child, &json!({"name":"util","version":"1.0.0"}));
            fs::write(child.join("local"), "older edit").unwrap();
        }
    };
    let untouched = root.join("untouched");
    seed(&untouched);
    let exercise = |oracle: Option<&Path>| {
        seed(root);
        let parent = modules(root).join("outer");
        let nested = parent.join("node_modules");
        let entry = |owner: &str, name: &str| {
            json!({
                "name":name,"version":"1.0.0","path":nested.join(owner).join("node_modules").join(name)
            })
        };
        let mut additions = vec![entry("keep", "wrappy")];
        if !partial {
            additions.push(entry("keep", "util"));
        }
        if pair {
            let mut extra = entry("keep", "another");
            extra["version"] = json!("2.0.0");
            additions.push(extra);
        }
        if shared {
            additions.push(entry("another", "util"));
        }
        let package = json!({"name":"outer","version":"1.0.0","path":parent});
        let expected = json!({
            "add":additions,"added":additions.len(),"remove":[],"removed":0,
            "change":[{"from":package,"to":package}],"changed":1,"audited":0,"funding":0
        });
        for preview in [true, false] {
            let mut args = vec!["update", "outer", "--json", "--long"];
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            if oracle.is_some() && shared && report != expected {
                // npm can visit the two owners in either order. Compare
                // the complete events without reordering either subtree.
                let mut alternate = expected.clone();
                alternate["add"].as_array_mut().unwrap().rotate_right(1);
                assert_eq!(report, alternate);
            } else {
                assert_eq!(report, expected);
            }
            if preview {
                compare_prefix(&prefix, &untouched.join("prefix"));
            }
        }
        assert!(!parent.join("local").exists());
        for pkg in &direct {
            let name = pkg["name"].as_str().unwrap();
            let dir = nested.join(name);
            assert_eq!(version(&dir), pkg["version"]);
            assert_eq!(fs::read_to_string(dir.join("local")).unwrap(), name);
        }
        for name in ["util", "wrappy"] {
            assert_eq!(
                version(&nested.join("keep/node_modules").join(name)),
                "1.0.0"
            );
        }
        if partial {
            assert_eq!(
                fs::read_to_string(nested.join("keep/node_modules/util/local")).unwrap(),
                "older edit"
            );
        }
        if pair {
            assert_eq!(version(&nested.join("keep/node_modules/another")), "2.0.0");
        }
        if shared {
            assert_eq!(version(&nested.join("another/node_modules/util")), "1.0.0");
        } else {
            assert!(!nested.join("another/node_modules").exists());
        }
    };
    exercise(None);
    if let Some(script) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let saved = root.join("mod-prefix");
        fs::rename(&prefix, &saved).unwrap();
        exercise(Some(Path::new(&script)));
        compare_prefix(&saved, &prefix);
    }
}

#[test]
fn current_global_parent_refreshes_hoisted_fanout() {
    grouped_update(
        &["keep"],
        &[("keep", &["util"]), ("util", &["alpha", "wrappy"])],
        &["wrappy", "alpha", "util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_branch_shared_by_two_retained_owners() {
    grouped_update(
        &["keep", "another"],
        &[
            ("keep", &["util"]),
            ("another", &["util"]),
            ("util", &["alpha", "wrappy"]),
        ],
        &["wrappy", "alpha", "util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_hoisted_diamond_once() {
    grouped_update(
        &["keep"],
        &[
            ("keep", &["zeta", "beta"]),
            ("zeta", &["alpha"]),
            ("beta", &["alpha"]),
        ],
        &["alpha", "zeta", "beta"],
    );
}

#[test]
fn current_global_parent_refreshes_a_four_package_hoisted_chain() {
    grouped_update(
        &["keep"],
        &[
            ("keep", &["zeta"]),
            ("zeta", &["beta"]),
            ("beta", &["alpha"]),
            ("alpha", &["gamma"]),
        ],
        &["gamma", "alpha", "beta", "zeta"],
    );
}

#[test]
fn current_global_parent_refreshes_concurrent_hoisted_requests_in_queue_order() {
    grouped_update(
        &["keep"],
        &[
            ("keep", &["zeta", "beta"]),
            ("zeta", &["alpha"]),
            ("beta", &["gamma"]),
        ],
        &["alpha", "gamma", "zeta", "beta"],
    );
}

#[test]
fn current_global_parent_refreshes_two_independent_missing_hoisted_branches() {
    grouped_update(
        &["keep", "another"],
        &[
            ("keep", &["zeta"]),
            ("another", &["beta"]),
            ("zeta", &["alpha"]),
            ("beta", &["gamma"]),
        ],
        &["alpha", "zeta", "gamma", "beta"],
    );
}

#[test]
fn current_global_parent_refreshes_a_branch_reusing_an_existing_hoisted_leaf() {
    grouped_update(
        &["keep", "alpha"],
        &[("keep", &["util"]), ("util", &["alpha", "wrappy"])],
        &["wrappy", "util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_missing_hoisted_cycle_once() {
    grouped_update(
        &["keep"],
        &[
            ("keep", &["util"]),
            ("util", &["alpha"]),
            ("alpha", &["util"]),
        ],
        &["alpha", "util"],
    );
}

#[test]
fn current_global_parent_refreshes_direct_and_transitive_branches_together() {
    grouped_update(
        &["keep"],
        &[
            ("outer", &["keep", "once"]),
            ("keep", &["util"]),
            ("once", &["wrappy"]),
            ("util", &["alpha"]),
        ],
        &["alpha", "wrappy", "util", "once"],
    );
}

#[test]
fn current_global_parent_refreshes_a_shared_branch_from_direct_and_retained_owners() {
    grouped_update(
        &["keep"],
        &[
            ("outer", &["keep", "once"]),
            ("keep", &["util"]),
            ("once", &["util"]),
            ("util", &["alpha"]),
        ],
        &["alpha", "util", "once"],
    );
}

#[test]
fn current_global_parent_refreshes_a_direct_branch_also_requested_by_a_sibling() {
    grouped_update(
        &["keep"],
        &[
            ("outer", &["keep", "util"]),
            ("keep", &["util"]),
            ("util", &["alpha"]),
        ],
        &["alpha", "util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_direct_branch_in_placement_order() {
    grouped_update(
        &["keep"],
        &[("outer", &["keep", "once"]), ("once", &["alpha"])],
        &["alpha", "once"],
    );
}

#[test]
fn current_global_parent_refreshes_a_direct_leaf_alongside_a_missing_branch() {
    grouped_update(
        &["keep"],
        &[
            ("outer", &["keep", "alpha"]),
            ("keep", &["util"]),
            ("util", &["wrappy"]),
        ],
        &["wrappy", "util", "alpha"],
    );
}

#[test]
fn current_global_parent_refreshes_a_new_branch_with_a_conflicting_child() {
    grouped_update(
        &["keep", "util"],
        &[("keep", &["once"]), ("once", &["util"])],
        &["once", "once/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_new_branch_with_both_placements() {
    grouped_update(
        &["keep", "util"],
        &[("keep", &["once"]), ("once", &["util", "alpha"])],
        &["alpha", "once", "once/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_new_branch_with_a_hoisted_grandchild() {
    grouped_update(
        &["keep", "util"],
        &[
            ("keep", &["once"]),
            ("once", &["util"]),
            ("util", &["alpha"]),
        ],
        &["alpha", "once", "once/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_new_branch_with_a_shared_grandchild() {
    grouped_update(
        &["keep", "util"],
        &[
            ("keep", &["once", "alpha"]),
            ("once", &["util"]),
            ("util", &["alpha"]),
        ],
        &["once", "once/node_modules/util", "alpha"],
    );
}

#[test]
fn current_global_parent_refreshes_a_new_branch_in_physical_depth_order() {
    grouped_update(
        &["keep", "util"],
        &[
            ("keep", &["once", "zeta"]),
            ("once", &["util"]),
            ("util", &["alpha"]),
            ("zeta", &["wrappy"]),
        ],
        &["alpha", "wrappy", "zeta", "once", "once/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_new_branch_with_a_hoisted_chain() {
    grouped_update(
        &["keep", "util"],
        &[
            ("keep", &["once"]),
            ("once", &["util"]),
            ("util", &["alpha"]),
            ("alpha", &["wrappy"]),
        ],
        &["wrappy", "alpha", "once", "once/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_new_branch_with_a_cycle() {
    grouped_update(
        &["keep", "util"],
        &[
            ("keep", &["once"]),
            ("once", &["util"]),
            ("util", &["once"]),
        ],
        &["once", "once/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_new_branch_and_its_independent_twin() {
    grouped_update(
        &["keep", "util"],
        &[
            ("keep", &["once", "zeta"]),
            ("once", &["util"]),
            ("zeta", &["util"]),
        ],
        &[
            "zeta",
            "zeta/node_modules/util",
            "once",
            "once/node_modules/util",
        ],
    );
}

#[test]
fn current_global_parent_refreshes_a_retained_branch_with_a_hoisted_grandchild() {
    grouped_update(
        &["keep", "util"],
        &[("keep", &["util"]), ("util", &["alpha"])],
        &["alpha", "keep/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_retained_branch_with_a_hoisted_chain() {
    grouped_update(
        &["keep", "util"],
        &[
            ("keep", &["util"]),
            ("util", &["alpha"]),
            ("alpha", &["wrappy"]),
        ],
        &["wrappy", "alpha", "keep/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_retained_branch_with_a_hoisted_diamond() {
    grouped_update(
        &["keep", "util"],
        &[
            ("keep", &["util"]),
            ("util", &["alpha", "zeta"]),
            ("alpha", &["wrappy"]),
            ("zeta", &["wrappy"]),
        ],
        &["wrappy", "zeta", "alpha", "keep/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_retained_branch_with_a_cycle_through_a_hoist() {
    grouped_update(
        &["keep", "util"],
        &[
            ("keep", &["util"]),
            ("util", &["alpha"]),
            ("alpha", &["keep"]),
        ],
        &["alpha", "keep/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_retained_branch_with_a_cycle_to_its_owner() {
    grouped_update(
        &["keep", "util"],
        &[("keep", &["util"]), ("util", &["keep"])],
        &["keep/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_retained_branch_with_hoisted_fanout() {
    grouped_update(
        &["keep", "util"],
        &[("keep", &["util"]), ("util", &["alpha", "zeta"])],
        &["zeta", "alpha", "keep/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_conflict_alongside_a_direct_request() {
    grouped_update(
        &["keep", "util"],
        &[("outer", &["util", "keep", "zeta"]), ("keep", &["util"])],
        &["zeta", "keep/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_conflict_alongside_a_direct_chain() {
    grouped_update(
        &["keep", "util"],
        &[
            ("outer", &["util", "keep", "zeta"]),
            ("keep", &["util"]),
            ("zeta", &["wrappy"]),
            ("util", &["alpha"]),
        ],
        &["alpha", "wrappy", "zeta", "keep/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_conflict_alongside_a_sibling_request() {
    grouped_update(
        &["keep", "util"],
        &[("keep", &["util", "zeta"])],
        &["zeta", "keep/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_conflict_alongside_a_sibling_chain() {
    grouped_update(
        &["keep", "util"],
        &[
            ("keep", &["util", "zeta"]),
            ("zeta", &["wrappy"]),
            ("util", &["alpha"]),
        ],
        &["alpha", "wrappy", "zeta", "keep/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_conflict_alongside_a_shared_child() {
    grouped_update(
        &["keep", "util"],
        &[
            ("keep", &["util", "zeta"]),
            ("zeta", &["alpha"]),
            ("util", &["alpha"]),
        ],
        &["alpha", "zeta", "keep/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_conflict_alongside_both_direct_and_sibling_branches() {
    grouped_update(
        &["keep", "util"],
        &[
            ("outer", &["util", "keep", "once"]),
            ("keep", &["util", "zeta"]),
            ("zeta", &["alpha"]),
            ("util", &["alpha"]),
            ("once", &["wrappy"]),
        ],
        &["alpha", "wrappy", "zeta", "once", "keep/node_modules/util"],
    );
}

#[test]
fn current_global_parent_refreshes_a_standalone_package_by_name() {
    standalone_update(&["outer"]);
}

#[test]
fn current_global_parent_refreshes_a_standalone_package_on_update_all() {
    standalone_update(&[]);
}

#[test]
fn current_global_parent_refreshes_a_repeated_named_request_once() {
    standalone_update(&["outer", "outer"]);
}

#[test]
fn named_update_refreshes_a_script_free_standalone_package_with_scripts_enabled() {
    standalone_update(&["outer", "--ignore-scripts=false"]);
}

#[test]
fn update_all_refreshes_a_script_free_standalone_package_with_scripts_enabled() {
    standalone_update(&["--ignore-scripts=false"]);
}

fn standalone_update(requests: &[&str]) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let parent = modules(root).join("outer");
    let pkg = json!({"name":"outer","version":"1.0.0"});
    let registry = json!([pkg]);
    let seed = |base: &Path| {
        let dir = modules(base).join("outer");
        write_package(&dir, &pkg);
        fs::write(dir.join("local"), "edit").unwrap();
    };
    let untouched = root.join("untouched");
    seed(&untouched);
    let entry = json!({"name":"outer","version":"1.0.0","path":parent});
    let expected = json!({
        "added":0,"add":[],"removed":0,"remove":[],"changed":1,
        "change":[{"from":entry,"to":entry}],"funding":0,"audited":0
    });
    let exercise = |oracle: Option<&Path>| {
        seed(root);
        for preview in [true, false] {
            let mut args = vec!["update", "--json", "--long"];
            args.extend_from_slice(requests);
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report, expected, "oracle={oracle:?}, preview={preview}");
            if preview {
                compare_prefix(&prefix, &untouched.join("prefix"));
            }
        }
        assert_eq!(version(&parent), "1.0.0");
        assert!(!parent.join("local").exists());
    };
    exercise(None);
    if let Some(script) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let saved = root.join("mod-prefix");
        fs::rename(&prefix, &saved).unwrap();
        exercise(Some(Path::new(&script)));
        compare_prefix(&saved, &prefix);
    }
}

#[test]
fn standalone_refresh_rejects_an_install_hook_missing_from_the_packument() {
    unexpected_install_hook(&[], "outer", false);
}

#[test]
fn named_parent_refresh_rejects_an_install_hook_missing_from_the_packument() {
    unexpected_install_hook(&["keep"], "outer", false);
}

#[test]
fn update_all_rejects_a_child_install_hook_missing_from_the_packument() {
    unexpected_install_hook(&["keep"], "keep", false);
}

#[test]
fn named_repair_rejects_a_missing_leaf_with_an_unexpected_install_hook() {
    unexpected_install_hook(&["keep"], "keep", true);
}

#[test]
fn update_all_rechecks_a_scoped_archive_before_replacing_a_complete_graph() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let outer = json!({"name":"outer","version":"1.0.0","dependencies":{"@scope/keep":"1"}});
    let keep = json!({"name":"@scope/keep","version":"1.0.0"});
    for base in [root, &root.join("untouched")] {
        let parent = modules(base).join("outer");
        write_package(&parent, &outer);
        let child = parent.join("node_modules/@scope/keep");
        write_package(&child, &keep);
        fs::write(child.join("local"), "edit").unwrap();
    }
    reject_unexpected_hook(root, json!([outer, keep]), "@scope/keep", false);
}

#[test]
fn update_all_keeps_partial_siblings_when_an_archive_contains_an_unexpected_hook() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let outer = json!({"name":"outer","version":"1.0.0","dependencies":{"keep":"1","tool":"1"}});
    let keep = json!({"name":"keep","version":"1.0.0"});
    for base in [root, &root.join("untouched")] {
        let parent = modules(base).join("outer");
        write_package(&parent, &outer);
        let child = parent.join("node_modules/keep");
        write_package(&child, &keep);
        fs::write(child.join("local"), "edit").unwrap();
    }
    reject_unexpected_hook(
        root,
        json!([outer, keep, {"name":"tool","version":"1.0.0"}]),
        "tool",
        false,
    );
}

#[test]
fn update_all_rechecks_a_newer_scoped_offer_before_upgrading() {
    reject_upgrade_hook("@scope/keep", false);
}

#[test]
fn update_all_rechecks_a_newer_direct_offer_before_upgrading() {
    reject_upgrade_hook("keep", false);
}

#[test]
fn update_all_rechecks_a_newer_scoped_offer_before_restoring_a_sibling() {
    reject_upgrade_hook("@scope/keep", true);
}

#[test]
fn update_all_rechecks_a_newer_direct_offer_before_restoring_a_sibling() {
    reject_upgrade_hook("keep", true);
}

fn reject_upgrade_hook(name: &str, partial: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut outer = json!({"name":"outer","version":"1.0.0","dependencies":{(name):"1"}});
    if partial {
        outer["dependencies"]["tool"] = json!("1");
    }
    let mut keep = json!({"name":name,"version":"1.0.0"});
    for base in [root, &root.join("untouched")] {
        let parent = modules(base).join("outer");
        write_package(&parent, &outer);
        let child = parent.join("node_modules").join(name);
        write_package(&child, &keep);
        fs::write(child.join("local"), "edit").unwrap();
    }
    keep["version"] = json!("1.1.0");
    reject_unexpected_hook(
        root,
        json!([outer, keep, {"name":"tool","version":"1.0.0"}]),
        name,
        false,
    );
}

#[test]
fn update_all_rejects_an_unexpected_install_hook_in_a_missing_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let outer = json!({"name":"outer","version":"1.0.0","dependencies":{"tool":"1"}});
    for base in [root, &root.join("untouched")] {
        let parent = modules(base).join("outer");
        write_package(&parent, &outer);
        fs::write(parent.join("local"), "edit").unwrap();
    }
    reject_unexpected_hook(
        root,
        json!([outer, {"name":"tool","version":"1.0.0"}]),
        "tool",
        false,
    );
}

#[test]
fn named_repair_checks_every_new_leaf_before_replacing_the_parent() {
    // The reverse placement order stages tool before keep.
    unexpected_install_hook(&["keep", "tool"], "keep", true);
}

#[test]
fn named_repair_rejects_an_unexpected_install_hook_in_a_missing_chain() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let outer = json!({"name":"outer","version":"1.0.0","dependencies":{"keep":"1"}});
    for base in [root, &root.join("untouched")] {
        let parent = modules(base).join("outer");
        write_package(&parent, &outer);
        fs::write(parent.join("local"), "edit").unwrap();
    }
    let offered = json!([
        outer,
        {"name":"keep","version":"1.0.0","dependencies":{"tool":"1"}},
        {"name":"tool","version":"1.0.0"}
    ]);
    reject_unexpected_hook(root, offered, "tool", true);
}

fn unexpected_install_hook(children: &[&str], selected: &str, missing: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut outer = json!({"name":"outer","version":"1.0.0"});
    let mut offered = vec![];
    for child in children {
        outer["dependencies"][*child] = json!("1");
        offered.push(json!({"name":child,"version":"1.0.0"}));
    }
    let seed = |base: &Path| {
        let parent = modules(base).join("outer");
        write_package(&parent, &outer);
        fs::write(parent.join("local"), "edit").unwrap();
        if !missing {
            for (name, child) in children.iter().zip(&offered) {
                write_package(&parent.join("node_modules").join(name), child);
            }
        }
    };
    let untouched = root.join("untouched");
    seed(root);
    seed(&untouched);
    offered.push(outer);
    reject_unexpected_hook(
        root,
        Value::Array(offered),
        selected,
        selected == "outer" || missing,
    );
}

fn reject_unexpected_hook(root: &Path, mut offered: Value, selected: &str, named: bool) {
    let index = offered
        .as_array()
        .unwrap()
        .iter()
        .position(|pkg| pkg["name"] == selected)
        .unwrap();
    offered[index]["scripts"] = json!({
        "install": "node -e \"require('node:fs').writeFileSync(process.env.HOME + '/hook-marker', 'ran')\""
    });
    let registry = json!({"registry":offered,"omitScriptMetadata":[selected]});
    let allow = format!("--allow-scripts={selected}");
    let mut args = vec!["update", "--ignore-scripts=false", allow.as_str()];
    if named {
        args.push("outer");
    }
    let out = run(root, &registry, &args, true);
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("EMANIFESTMISMATCH"),
        "{out:?}"
    );
    assert!(!root.join("hook-marker").exists());
    compare_prefix(&root.join("prefix"), &root.join("untouched/prefix"));
}

#[test]
fn named_update_preserves_edits_in_an_installed_shared_graph() {
    installed_shared_update(false);
}

#[test]
fn named_update_retains_a_complete_shared_graph_with_scripts_enabled() {
    installed_shared_update(true);
}

#[test]
fn named_update_retains_a_hoisted_child_without_a_direct_request() {
    grouped_update(
        &["keep", "tool"],
        &[("outer", &["keep"]), ("keep", &["tool"])],
        &[],
    );
}

#[test]
fn named_update_retains_a_hoisted_child_with_scripts_enabled() {
    grouped_update_with_options(
        &["keep", "tool"],
        &[("outer", &["keep"]), ("keep", &["tool"])],
        &[],
        &[],
        true,
    );
}

#[test]
fn named_update_retains_a_complete_hoisted_cycle_with_scripts_enabled() {
    grouped_update_with_options(
        &["keep", "tool"],
        &[
            ("outer", &["keep"]),
            ("keep", &["tool"]),
            ("tool", &["keep"]),
        ],
        &[],
        &[],
        true,
    );
}

#[test]
fn named_update_keeps_unreachable_siblings_beside_a_complete_hoisted_chain() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let registry = json!([
        {"name":"outer","version":"1.0.0","dependencies":{"keep":"1"}},
        {"name":"keep","version":"1.0.0","dependencies":{"tool":"1"}},
        {"name":"tool","version":"1.0.0"},
        {"name":"extra","version":"1.0.0"}
    ]);
    for base in [root, &root.join("untouched")] {
        let parent = modules(base).join("outer");
        for pkg in registry.as_array().unwrap() {
            let name = pkg["name"].as_str().unwrap();
            let dir = if name == "outer" {
                parent.clone()
            } else {
                parent.join("node_modules").join(name)
            };
            write_package(&dir, pkg);
            fs::write(dir.join("local"), "edit").unwrap();
        }
    }
    let out = run(root, &registry, &["update", "outer", "--json"], true);
    assert!(out.status.success(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["changed"], 0, "{report}");
    compare_prefix(&root.join("prefix"), &root.join("untouched/prefix"));
}

#[test]
fn named_parent_only_refresh_does_not_apply_to_an_install_hook() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let parent = modules(root).join("outer");
    let outer = json!({"name":"outer","version":"1.0.0","dependencies":{"keep":"1"}});
    let child = json!({"name":"keep","version":"1.0.0"});
    write_package(&parent, &outer);
    write_package(&parent.join("node_modules/keep"), &child);
    fs::write(parent.join("local"), "edit").unwrap();
    let mut offered = outer.clone();
    offered["scripts"] = json!({"install":"node -e \"process.exit(99)\""});
    let out = run(
        root,
        &json!([offered, child]),
        &["update", "outer", "--ignore-scripts=false", "--json"],
        true,
    );
    assert!(out.status.success(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["changed"], 0, "{report}");
    assert_eq!(fs::read_to_string(parent.join("local")).unwrap(), "edit");
}

fn installed_shared_update(scripts: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let parent = modules(root).join("outer");
    let nested = parent.join("node_modules");
    let registry = json!([
        {"name":"outer","version":"1.0.0","dependencies":{"keep":"1","tool":"1"}},
        {"name":"keep","version":"1.0.0","dependencies":{"tool":"1"}},
        {"name":"tool","version":"1.0.0"}
    ]);
    let oracle = std::env::var_os("MODPKG_NPM_ORACLE").map(PathBuf::from);
    // In differential runs the native update must consume the prefix
    // created by npm itself, including any files it adds during install.
    let seed = || {
        let out = invoke(
            root,
            &registry,
            &["install", "outer"],
            true,
            oracle.as_deref(),
        );
        assert!(out.status.success(), "{out:?}");
        for dir in [parent.clone(), nested.join("keep"), nested.join("tool")] {
            fs::write(dir.join("local"), "edit").unwrap();
        }
    };
    let untouched = root.join("untouched");
    seed();
    fs::rename(&prefix, &untouched).unwrap();
    seed();
    let entry = json!({"name":"outer","version":"1.0.0","path":parent});
    let expected = json!({
        "added":0,"add":[],"removed":0,"remove":[],"changed":1,
        "change":[{"from":entry,"to":entry}],"funding":0,"audited":0
    });
    let exercise = |client: Option<&Path>| {
        for preview in [true, false] {
            let mut args = vec!["update", "outer", "--json", "--long"];
            if scripts {
                args.push("--ignore-scripts=false");
            }
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, client);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report, expected, "client={client:?}, preview={preview}");
            if preview {
                compare_prefix(&prefix, &untouched);
            }
        }
        assert!(!parent.join("local").exists());
        for name in ["keep", "tool"] {
            let dir = nested.join(name);
            assert_eq!(fs::read_to_string(dir.join("local")).unwrap(), "edit");
            assert_eq!(version(&dir), "1.0.0");
        }
    };
    exercise(None);
    if let Some(script) = oracle.as_deref() {
        let saved = root.join("mod-prefix");
        fs::rename(&prefix, &saved).unwrap();
        seed();
        exercise(Some(script));
        compare_prefix(&saved, &prefix);
    }
}

#[test]
fn standalone_update_preserves_untracked_dependencies_and_source_markers() {
    for field in ["node_modules", "_resolved", "_integrity"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = json!({"name":"outer","version":"1.0.0"});
        let seed = |base: &Path| {
            let dir = modules(base).join("outer");
            let mut installed = pkg.clone();
            if field == "node_modules" {
                fs::create_dir_all(dir.join("node_modules")).unwrap();
                fs::write(dir.join("node_modules/.local"), "edit").unwrap();
            } else {
                installed[field] = json!("file:../local");
            }
            write_package(&dir, &installed);
            fs::write(dir.join("local"), "edit").unwrap();
        };
        seed(root);
        let untouched = root.join("untouched");
        seed(&untouched);
        let out = run(root, &json!([pkg]), &["update", "outer", "--json"], true);
        assert!(out.status.success(), "{out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["changed"], 0, "{field}");
        compare_prefix(&root.join("prefix"), &untouched.join("prefix"));
    }
}

#[test]
fn current_global_parent_refreshes_only_the_parent_of_a_satisfied_direct_child() {
    grouped_update(&["keep"], &[], &[]);
}

#[test]
fn current_global_parent_refreshes_only_the_parent_of_two_satisfied_siblings() {
    grouped_update(&["keep", "tool"], &[], &[]);
}

#[test]
fn current_global_parent_refreshes_only_the_parent_of_a_satisfied_hoist() {
    grouped_update(&["keep", "tool"], &[("keep", &["tool"])], &[]);
}

#[test]
fn current_global_parent_refreshes_while_preserving_an_older_satisfying_leaf() {
    grouped_update_with_newer_offers(&["keep"], &[], &[], &["keep"]);
}

#[test]
fn current_global_parent_refreshes_while_preserving_two_older_satisfying_leaves() {
    grouped_update_with_newer_offers(&["keep", "tool"], &[], &[], &["keep", "tool"]);
}

#[test]
fn current_global_parent_refreshes_while_preserving_an_older_satisfying_shared_leaf() {
    grouped_update_with_newer_offers(&["keep", "tool"], &[("keep", &["tool"])], &[], &["tool"]);
}

#[test]
fn current_global_parent_refreshes_while_preserving_an_older_hoist_owner() {
    grouped_update_with_newer_offers(&["keep", "tool"], &[("keep", &["tool"])], &[], &["keep"]);
}

#[test]
fn current_global_parent_restores_a_missing_dependency_of_an_older_owner() {
    grouped_update_with_newer_offers(&["keep"], &[("keep", &["tool"])], &["tool"], &["keep"]);
}

#[test]
fn current_global_parent_restores_a_missing_direct_leaf_shared_with_an_older_owner() {
    grouped_update_with_newer_offers(
        &["keep"],
        &[("outer", &["keep", "tool"]), ("keep", &["tool"])],
        &["tool"],
        &["keep"],
    );
}

#[test]
fn current_global_parent_refreshes_while_preserving_an_older_cycle_member() {
    grouped_update_with_newer_offers(
        &["keep", "tool"],
        &[("keep", &["tool"]), ("tool", &["keep"])],
        &[],
        &["keep"],
    );
}

#[test]
fn current_global_parent_refreshes_while_preserving_an_older_cycle() {
    grouped_update_with_newer_offers(
        &["keep", "tool"],
        &[("keep", &["tool"]), ("tool", &["keep"])],
        &[],
        &["keep", "tool"],
    );
}

fn grouped_update(installed: &[&str], edges: &[(&str, &[&str])], additions: &[&str]) {
    grouped_update_with_newer_offers(installed, edges, additions, &[]);
}

#[test]
fn named_update_reports_fresh_additions_by_placement_before_path_order() {
    grouped_update(
        &[],
        &[("outer", &["tool"]), ("tool", &["keep"])],
        &["keep", "tool"],
    );
}

#[test]
fn named_update_keeps_an_older_sibling_of_a_missing_leaf_with_scripts_enabled() {
    grouped_update_with_options(
        &["keep"],
        &[("outer", &["keep", "tool"])],
        &["tool"],
        &["keep"],
        true,
    );
}

#[test]
fn named_update_repairs_an_older_owners_missing_leaf_with_scripts_enabled() {
    grouped_update_with_options(
        &["keep"],
        &[("keep", &["tool"])],
        &["tool"],
        &["keep"],
        true,
    );
}

#[test]
fn named_update_restores_a_leaf_shared_with_an_older_owner_with_scripts_enabled() {
    grouped_update_with_options(
        &["keep"],
        &[("outer", &["keep", "tool"]), ("keep", &["tool"])],
        &["tool"],
        &["keep"],
        true,
    );
}

#[test]
fn named_update_restores_a_missing_script_free_leaf_with_scripts_enabled() {
    grouped_update_with_options(&[], &[("outer", &["tool"])], &["tool"], &[], true);
}

#[test]
fn named_update_restores_one_missing_leaf_beside_an_edit_with_scripts_enabled() {
    grouped_update_with_options(
        &["keep"],
        &[("outer", &["keep", "tool"])],
        &["tool"],
        &[],
        true,
    );
}

#[test]
fn named_update_restores_a_missing_hoisted_leaf_with_scripts_enabled() {
    grouped_update_with_options(&["keep"], &[("keep", &["tool"])], &["tool"], &[], true);
}

#[test]
fn named_update_preserves_an_installed_child_of_a_missing_owner_with_scripts_enabled() {
    grouped_update_with_options(
        &["keep"],
        &[("outer", &["keep", "tool"]), ("tool", &["keep"])],
        &["tool"],
        &[],
        true,
    );
}

#[test]
fn named_update_preserves_an_installed_cycle_member_with_scripts_enabled() {
    grouped_update_with_options(
        &["keep"],
        &[("keep", &["tool"]), ("tool", &["keep"])],
        &["tool"],
        &[],
        true,
    );
}

#[test]
fn named_update_restores_the_middle_of_a_chain_with_scripts_enabled() {
    grouped_update_with_options(
        &["keep", "third"],
        &[("third", &["tool"]), ("tool", &["keep"])],
        &["tool"],
        &[],
        true,
    );
}

#[test]
fn named_update_restores_a_missing_chain_with_scripts_enabled() {
    grouped_update_with_options(
        &[],
        &[("outer", &["keep"]), ("keep", &["tool"])],
        &["tool", "keep"],
        &[],
        true,
    );
}

#[test]
fn named_update_restores_a_missing_chain_beside_a_sibling_with_scripts_enabled() {
    grouped_update_with_options(
        &["third"],
        &[("outer", &["keep", "third"]), ("keep", &["tool"])],
        &["tool", "keep"],
        &[],
        true,
    );
}

#[test]
fn named_update_restores_a_missing_hoisted_chain_with_scripts_enabled() {
    grouped_update_with_options(
        &["third"],
        &[("third", &["keep"]), ("keep", &["tool"])],
        &["tool", "keep"],
        &[],
        true,
    );
}

#[test]
fn named_update_restores_a_missing_cycle_once_with_scripts_enabled() {
    grouped_update_with_options(
        &[],
        &[
            ("outer", &["keep"]),
            ("keep", &["tool"]),
            ("tool", &["keep"]),
        ],
        &["tool", "keep"],
        &[],
        true,
    );
}

#[test]
fn named_update_restores_multiple_missing_leaves_with_scripts_enabled() {
    grouped_update_with_options(
        &[],
        &[("outer", &["keep", "tool"])],
        &["tool", "keep"],
        &[],
        true,
    );
}

#[test]
fn named_update_retains_a_sibling_of_multiple_missing_leaves_with_scripts_enabled() {
    grouped_update_with_options(
        &["third"],
        &[("outer", &["keep", "tool", "third"])],
        &["tool", "keep"],
        &[],
        true,
    );
}

#[test]
fn named_update_restores_a_shared_direct_request_once_with_scripts_enabled() {
    grouped_update_with_options(
        &["keep"],
        &[("outer", &["keep", "tool"]), ("keep", &["tool"])],
        &["tool"],
        &[],
        true,
    );
}

#[test]
fn named_update_restores_a_shared_hoisted_request_once_with_scripts_enabled() {
    grouped_update_with_options(
        &["keep", "third"],
        &[("keep", &["tool"]), ("third", &["tool"])],
        &["tool"],
        &[],
        true,
    );
}

fn grouped_update_with_newer_offers(
    installed: &[&str],
    edges: &[(&str, &[&str])],
    additions: &[&str],
    newer: &[&str],
) {
    grouped_update_with_options(installed, edges, additions, newer, false);
}

fn grouped_update_with_options(
    installed: &[&str],
    edges: &[(&str, &[&str])],
    additions: &[&str],
    newer: &[&str],
    scripts: bool,
) {
    run_grouped_update(installed, edges, additions, newer, scripts, true);
}

const PRIVATE_COPIES: [&str; 2] = ["other/node_modules/util", "keep/node_modules/util"];

const SCOPED_PRIVATE_COPIES: [&str; 2] = [
    "@scope/other/node_modules/util",
    "@scope/keep/node_modules/util",
];

#[test]
fn named_update_restores_private_copies_below_two_scoped_private_owners() {
    grouped_update_with_options(
        &["@scope/keep", "@scope/other", "util"],
        &[("@scope/keep", &["util"]), ("@scope/other", &["util"])],
        &SCOPED_PRIVATE_COPIES,
        &[],
        true,
    );
}

#[test]
fn named_update_adds_private_copies_below_two_retained_owners_with_scripts_enabled() {
    grouped_update_with_options(
        &["keep", "other", "util"],
        &[("keep", &["util"]), ("other", &["util"])],
        &PRIVATE_COPIES,
        &[],
        true,
    );
}

#[test]
fn update_all_restores_a_missing_script_free_branch() {
    run_grouped_update(&[], &[("outer", &["tool"])], &["tool"], &[], true, false);
}

#[test]
fn update_all_reports_a_missing_script_free_chain_in_placement_order() {
    run_grouped_update(
        &[],
        &[("outer", &["tool"]), ("tool", &["keep"])],
        &["keep", "tool"],
        &[],
        true,
        false,
    );
}

#[test]
fn update_all_refreshes_a_sibling_of_a_missing_script_free_leaf() {
    run_grouped_update(
        &["keep"],
        &[("outer", &["keep", "tool"])],
        &["tool"],
        &[],
        true,
        false,
    );
}

#[test]
fn update_all_refreshes_the_owner_of_a_missing_hoisted_script_free_leaf() {
    run_grouped_update(
        &["keep"],
        &[("keep", &["tool"])],
        &["tool"],
        &[],
        true,
        false,
    );
}

#[test]
fn update_all_restores_a_missing_sibling_with_scripts_disabled() {
    run_grouped_update(
        &["keep"],
        &[("outer", &["keep", "tool"])],
        &["tool"],
        &[],
        false,
        false,
    );
}

#[test]
fn update_all_restores_a_missing_hoist_with_scripts_disabled() {
    run_grouped_update(
        &["keep"],
        &[("keep", &["tool"])],
        &["tool"],
        &[],
        false,
        false,
    );
}

#[test]
fn named_update_restores_a_fresh_scoped_leaf_with_scripts_enabled() {
    grouped_update_with_options(
        &[],
        &[("outer", &["@scope/tool"])],
        &["@scope/tool"],
        &[],
        true,
    );
}

#[test]
fn update_all_restores_a_fresh_scoped_leaf_with_scripts_enabled() {
    run_grouped_update(
        &[],
        &[("outer", &["@scope/tool"])],
        &["@scope/tool"],
        &[],
        true,
        false,
    );
}

#[test]
fn named_update_restores_two_missing_children_of_the_same_scope() {
    grouped_update_with_options(
        &[],
        &[("outer", &["@scope/keep", "@scope/tool"])],
        &["@scope/tool", "@scope/keep"],
        &[],
        true,
    );
}

#[test]
fn named_update_orders_a_fresh_scoped_owner_and_its_hoisted_child() {
    grouped_update_with_options(
        &[],
        &[("outer", &["@scope/tool"]), ("@scope/tool", &["keep"])],
        &["keep", "@scope/tool"],
        &[],
        true,
    );
}

#[test]
fn named_update_adds_a_new_scope_beside_an_edited_sibling() {
    grouped_update_with_options(
        &["keep"],
        &[("outer", &["keep", "@scope/tool"])],
        &["@scope/tool"],
        &[],
        true,
    );
}

#[test]
fn named_update_adds_a_new_scope_for_an_edited_owners_request() {
    grouped_update_with_options(
        &["keep"],
        &[("keep", &["@scope/tool"])],
        &["@scope/tool"],
        &[],
        true,
    );
}

#[test]
fn named_update_adds_a_new_scope_for_a_shared_request_once() {
    grouped_update_with_options(
        &["keep"],
        &[
            ("outer", &["keep", "@scope/tool"]),
            ("keep", &["@scope/tool"]),
        ],
        &["@scope/tool"],
        &[],
        true,
    );
}

#[test]
fn named_update_preserves_an_edited_sibling_in_an_existing_scope() {
    grouped_update_with_options(
        &["@scope/keep"],
        &[("outer", &["@scope/keep", "@scope/tool"])],
        &["@scope/tool"],
        &[],
        true,
    );
}

#[test]
fn named_update_retains_a_complete_scoped_sibling() {
    grouped_update_with_options(&["@scope/keep"], &[], &[], &[], true);
}

#[test]
fn named_update_retains_two_complete_scoped_siblings() {
    grouped_update_with_options(&["@scope/keep", "@scope/tool"], &[], &[], &[], true);
}

#[test]
fn update_all_refreshes_a_complete_script_free_scoped_child() {
    run_grouped_update(&["@scope/keep"], &[], &[], &[], true, false);
}

#[test]
fn update_all_restores_a_new_scope_and_refreshes_an_unscoped_sibling() {
    run_grouped_update(
        &["keep"],
        &[("outer", &["keep", "@scope/tool"])],
        &["@scope/tool"],
        &[],
        true,
        false,
    );
}

#[test]
fn update_all_restores_a_new_scope_and_refreshes_the_requesting_owner() {
    run_grouped_update(
        &["keep"],
        &[("keep", &["@scope/tool"])],
        &["@scope/tool"],
        &[],
        true,
        false,
    );
}

#[test]
fn update_all_restores_a_shared_scope_request_once() {
    run_grouped_update(
        &["keep"],
        &[
            ("outer", &["keep", "@scope/tool"]),
            ("keep", &["@scope/tool"]),
        ],
        &["@scope/tool"],
        &[],
        true,
        false,
    );
}

#[test]
fn update_all_adds_a_missing_member_of_a_scope_and_refreshes_its_sibling() {
    run_grouped_update(
        &["@scope/keep"],
        &[("outer", &["@scope/keep", "@scope/tool"])],
        &["@scope/tool"],
        &[],
        true,
        false,
    );
}

#[test]
fn named_update_retains_complete_scoped_siblings_with_scripts_disabled() {
    grouped_update(&["@scope/keep"], &[], &[]);
}

#[test]
fn update_all_refreshes_a_complete_scoped_sibling_with_scripts_disabled() {
    run_grouped_update(&["@scope/keep"], &[], &[], &[], false, false);
}

#[test]
fn named_update_adds_to_an_existing_scope_with_scripts_disabled() {
    grouped_update(
        &["@scope/keep"],
        &[("outer", &["@scope/keep", "@scope/tool"])],
        &["@scope/tool"],
    );
}

#[test]
fn named_update_keeps_an_older_scoped_sibling_when_restoring_a_missing_member() {
    grouped_update_with_options(
        &["@scope/keep"],
        &[("outer", &["@scope/keep", "@scope/tool"])],
        &["@scope/tool"],
        &["@scope/keep"],
        true,
    );
}

#[test]
fn named_update_keeps_an_older_scoped_sibling_in_a_complete_graph() {
    grouped_update_with_options(&["@scope/keep"], &[], &[], &["@scope/keep"], true);
}

#[test]
fn named_update_restores_a_hoisted_leaf_requested_by_a_scoped_owner() {
    grouped_update_with_options(
        &["@scope/keep"],
        &[("@scope/keep", &["tool"])],
        &["tool"],
        &[],
        true,
    );
}

#[test]
fn update_all_restores_a_hoisted_leaf_requested_by_a_scoped_owner() {
    run_grouped_update(
        &["@scope/keep"],
        &[("@scope/keep", &["tool"])],
        &["tool"],
        &[],
        true,
        false,
    );
}

#[test]
fn named_update_restores_a_scoped_hoist_requested_by_a_scoped_owner() {
    grouped_update_with_options(
        &["@scope/keep"],
        &[("@scope/keep", &["@scope/tool"])],
        &["@scope/tool"],
        &[],
        true,
    );
}

#[test]
fn named_update_retains_a_complete_scoped_owner_and_hoisted_leaf() {
    grouped_update_with_options(
        &["@scope/keep", "tool"],
        &[("outer", &["@scope/keep"]), ("@scope/keep", &["tool"])],
        &[],
        &[],
        true,
    );
}

#[test]
fn named_update_retains_a_complete_shared_scoped_dependency() {
    grouped_update_with_options(
        &["keep", "@scope/tool"],
        &[
            ("outer", &["keep", "@scope/tool"]),
            ("keep", &["@scope/tool"]),
        ],
        &[],
        &[],
        true,
    );
}

#[test]
fn named_update_retains_a_complete_hoisted_scoped_dependency() {
    grouped_update_with_options(
        &["keep", "@scope/tool"],
        &[("outer", &["keep"]), ("keep", &["@scope/tool"])],
        &[],
        &[],
        true,
    );
}

#[test]
fn named_update_retains_a_complete_transitive_scoped_dependency() {
    grouped_update_with_options(
        &["@scope/keep", "@scope/tool"],
        &[
            ("outer", &["@scope/keep"]),
            ("@scope/keep", &["@scope/tool"]),
        ],
        &[],
        &[],
        true,
    );
}

#[test]
fn named_update_retains_a_complete_cyclic_scoped_dependency() {
    grouped_update_with_options(
        &["@scope/keep", "@scope/tool"],
        &[
            ("outer", &["@scope/keep"]),
            ("@scope/keep", &["@scope/tool"]),
            ("@scope/tool", &["@scope/keep"]),
        ],
        &[],
        &[],
        true,
    );
}

#[test]
fn named_update_restores_a_missing_sibling_of_a_shared_scoped_dependency() {
    grouped_update_with_options(
        &["keep", "@scope/tool"],
        &[
            ("outer", &["missing", "keep", "@scope/tool"]),
            ("keep", &["@scope/tool"]),
        ],
        &["missing"],
        &[],
        true,
    );
}

#[test]
fn named_update_restores_a_missing_sibling_of_a_hoisted_scoped_dependency() {
    grouped_update_with_options(
        &["keep", "@scope/tool"],
        &[("outer", &["missing", "keep"]), ("keep", &["@scope/tool"])],
        &["missing"],
        &[],
        true,
    );
}

#[test]
fn named_update_restores_a_missing_sibling_of_a_transitive_scoped_dependency() {
    grouped_update_with_options(
        &["@scope/keep", "@scope/tool"],
        &[
            ("outer", &["missing", "@scope/keep"]),
            ("@scope/keep", &["@scope/tool"]),
        ],
        &["missing"],
        &[],
        true,
    );
}

#[test]
fn named_update_restores_a_missing_sibling_of_a_cyclic_scoped_dependency() {
    grouped_update_with_options(
        &["@scope/keep", "@scope/tool"],
        &[
            ("outer", &["missing", "@scope/keep"]),
            ("@scope/keep", &["@scope/tool"]),
            ("@scope/tool", &["@scope/keep"]),
        ],
        &["missing"],
        &[],
        true,
    );
}

#[test]
fn update_all_upgrades_an_older_scoped_sibling_in_a_complete_graph() {
    run_grouped_update(&["@scope/keep"], &[], &[], &["@scope/keep"], true, false);
}

#[test]
fn update_all_upgrades_an_older_scoped_sibling_when_restoring_a_missing_member() {
    run_grouped_update(
        &["@scope/keep"],
        &[("outer", &["@scope/keep", "@scope/tool"])],
        &["@scope/tool"],
        &["@scope/keep"],
        true,
        false,
    );
}

#[test]
fn update_all_upgrades_an_older_direct_sibling_in_a_complete_graph() {
    run_grouped_update(&["keep"], &[], &[], &["keep"], true, false);
}

#[test]
fn update_all_upgrades_an_older_direct_sibling_when_restoring_a_missing_member() {
    run_grouped_update(
        &["keep"],
        &[("outer", &["keep", "tool"])],
        &["tool"],
        &["keep"],
        true,
        false,
    );
}

#[test]
fn update_all_upgrades_an_older_direct_owner_when_restoring_a_hoist() {
    run_grouped_update(
        &["keep"],
        &[("keep", &["tool"])],
        &["tool"],
        &["keep"],
        true,
        false,
    );
}

#[test]
fn update_all_upgrades_an_older_direct_owner_when_restoring_a_shared_request() {
    run_grouped_update(
        &["keep"],
        &[("outer", &["keep", "tool"]), ("keep", &["tool"])],
        &["tool"],
        &["keep"],
        true,
        false,
    );
}

#[test]
fn update_all_upgrades_an_older_transitive_leaf_in_a_complete_graph() {
    run_grouped_update(
        &["tool", "keep"],
        &[("outer", &["tool"]), ("tool", &["keep"])],
        &[],
        &["keep"],
        true,
        false,
    );
}

#[test]
fn update_all_upgrades_an_older_transitive_leaf_when_restoring_a_missing_member() {
    run_grouped_update(
        &["tool", "keep"],
        &[("outer", &["tool", "third"]), ("tool", &["keep"])],
        &["third"],
        &["keep"],
        true,
        false,
    );
}

#[test]
fn named_update_refreshes_a_sole_invalid_leaf_with_scripts_enabled() {
    invalid_script_free_leaf("tool", true, InvalidFixture::Single);
}

#[test]
fn update_all_refreshes_a_sole_invalid_leaf_with_scripts_enabled() {
    invalid_script_free_leaf("tool", false, InvalidFixture::Single);
}

#[test]
fn named_update_refreshes_a_sole_invalid_scoped_leaf_with_scripts_enabled() {
    invalid_script_free_leaf("@scope/tool", true, InvalidFixture::Single);
}

#[test]
fn update_all_refreshes_a_sole_invalid_scoped_leaf_with_scripts_enabled() {
    invalid_script_free_leaf("@scope/tool", false, InvalidFixture::Single);
}

#[test]
fn named_update_rejects_an_unexpected_hook_in_a_sole_invalid_leaf() {
    invalid_script_free_leaf("tool", true, InvalidFixture::Hook);
}

#[test]
fn update_all_rejects_an_unexpected_hook_in_a_sole_invalid_scoped_leaf() {
    invalid_script_free_leaf("@scope/tool", false, InvalidFixture::Hook);
}

#[test]
fn named_update_refreshes_a_sole_invalid_scoped_leaf_with_scripts_disabled() {
    invalid_script_free_leaf("@scope/tool", true, InvalidFixture::Disabled);
}

#[test]
fn update_all_refreshes_a_sole_invalid_scoped_leaf_with_scripts_disabled() {
    invalid_script_free_leaf("@scope/tool", false, InvalidFixture::Disabled);
}

#[test]
fn named_update_preserves_a_valid_sibling_of_an_invalid_leaf() {
    invalid_script_free_leaf("tool", true, InvalidFixture::Sibling);
}

#[test]
fn named_update_preserves_a_valid_sibling_of_an_invalid_scoped_leaf() {
    invalid_script_free_leaf("@scope/tool", true, InvalidFixture::Sibling);
}

#[test]
fn update_all_refreshes_a_valid_sibling_of_an_invalid_leaf() {
    invalid_script_free_leaf("tool", false, InvalidFixture::Sibling);
}

#[test]
fn update_all_refreshes_a_valid_sibling_of_an_invalid_scoped_leaf() {
    invalid_script_free_leaf("@scope/tool", false, InvalidFixture::Sibling);
}

#[test]
fn named_update_does_not_retire_a_valid_sibling_of_an_invalid_scoped_leaf_with_a_hidden_hook() {
    invalid_script_free_leaf("@scope/tool", true, InvalidFixture::SiblingHook);
}

#[test]
fn named_update_restores_a_missing_sibling_of_an_invalid_leaf() {
    invalid_script_free_leaf("tool", true, InvalidFixture::Missing);
}

#[test]
fn update_all_restores_a_missing_sibling_of_an_invalid_leaf() {
    invalid_script_free_leaf("tool", false, InvalidFixture::Missing);
}

#[test]
fn named_update_restores_a_missing_sibling_of_an_invalid_scoped_leaf() {
    invalid_script_free_leaf("@scope/tool", true, InvalidFixture::Missing);
}

#[test]
fn update_all_restores_a_missing_sibling_of_an_invalid_scoped_leaf() {
    invalid_script_free_leaf("@scope/tool", false, InvalidFixture::Missing);
}

#[test]
fn named_update_rejects_a_hidden_hook_on_a_missing_sibling_of_an_invalid_leaf() {
    invalid_script_free_leaf("tool", true, InvalidFixture::MissingHook);
}

#[test]
fn update_all_rejects_a_hidden_hook_on_a_missing_sibling_of_an_invalid_scoped_leaf() {
    invalid_script_free_leaf("@scope/tool", false, InvalidFixture::MissingHook);
}

#[test]
fn named_update_preserves_an_older_sibling_of_an_invalid_leaf() {
    invalid_script_free_leaf("tool", true, InvalidFixture::Older);
}

#[test]
fn update_all_upgrades_an_older_sibling_of_an_invalid_leaf() {
    invalid_script_free_leaf("tool", false, InvalidFixture::Older);
}

#[test]
fn named_update_preserves_an_older_sibling_of_an_invalid_scoped_leaf() {
    invalid_script_free_leaf("@scope/tool", true, InvalidFixture::Older);
}

#[test]
fn update_all_upgrades_an_older_sibling_of_an_invalid_scoped_leaf() {
    invalid_script_free_leaf("@scope/tool", false, InvalidFixture::Older);
}

#[test]
fn update_all_rejects_a_hidden_hook_on_an_older_sibling_of_an_invalid_leaf() {
    invalid_script_free_leaf("tool", false, InvalidFixture::OlderHook);
}

#[test]
fn named_update_replaces_a_shared_invalid_leaf_once_with_scripts_enabled() {
    invalid_script_free_leaf("tool", true, InvalidFixture::Shared);
}

#[test]
fn update_all_replaces_a_shared_invalid_leaf_once_with_scripts_enabled() {
    invalid_script_free_leaf("tool", false, InvalidFixture::Shared);
}

#[test]
fn named_update_replaces_a_shared_invalid_scoped_leaf_once_with_scripts_enabled() {
    invalid_script_free_leaf("@scope/tool", true, InvalidFixture::Shared);
}

#[test]
fn update_all_replaces_a_shared_invalid_scoped_leaf_once_with_scripts_enabled() {
    invalid_script_free_leaf("@scope/tool", false, InvalidFixture::Shared);
}

#[test]
fn named_update_replaces_an_invalid_hoist_with_scripts_enabled() {
    invalid_script_free_leaf("tool", true, InvalidFixture::Hoist);
}

#[test]
fn update_all_replaces_an_invalid_hoist_with_scripts_enabled() {
    invalid_script_free_leaf("tool", false, InvalidFixture::Hoist);
}

#[test]
fn named_update_replaces_an_invalid_hoist_in_a_scope_with_scripts_enabled() {
    invalid_script_free_leaf("@scope/tool", true, InvalidFixture::Hoist);
}

#[test]
fn update_all_replaces_an_invalid_hoist_in_a_scope_with_scripts_enabled() {
    invalid_script_free_leaf("@scope/tool", false, InvalidFixture::Hoist);
}

#[test]
fn named_update_retains_an_older_owner_of_a_shared_invalid_leaf() {
    invalid_script_free_leaf("tool", true, InvalidFixture::OlderOwner);
}

#[test]
fn named_update_retains_an_older_owner_of_a_shared_invalid_scoped_leaf() {
    invalid_script_free_leaf("@scope/tool", true, InvalidFixture::OlderOwner);
}

#[test]
fn named_update_rechecks_a_new_offer_for_an_older_owner_of_a_shared_invalid_leaf() {
    invalid_script_free_leaf("tool", true, InvalidFixture::OlderOwnerHook);
}

#[test]
fn named_update_preserves_a_broader_request_for_a_shared_invalid_leaf() {
    invalid_script_free_leaf("tool", true, InvalidFixture::Broad);
}

#[test]
fn named_update_preserves_a_broader_request_for_a_shared_invalid_scoped_leaf() {
    invalid_script_free_leaf("@scope/tool", true, InvalidFixture::Broad);
}

#[test]
fn update_all_reports_the_valid_sibling_of_an_invalid_leaf_with_scripts_disabled() {
    invalid_script_free_leaf("tool", false, InvalidFixture::DisabledSibling);
}

#[test]
fn update_all_reports_the_valid_sibling_of_an_invalid_scoped_leaf_with_scripts_disabled() {
    invalid_script_free_leaf("@scope/tool", false, InvalidFixture::DisabledSibling);
}

#[test]
fn update_all_reports_a_missing_sibling_of_an_invalid_leaf_with_scripts_disabled() {
    invalid_script_free_leaf("tool", false, InvalidFixture::DisabledMissing);
}

#[test]
fn update_all_reports_a_missing_sibling_of_an_invalid_scoped_leaf_with_scripts_disabled() {
    invalid_script_free_leaf("@scope/tool", false, InvalidFixture::DisabledMissing);
}

#[test]
fn named_update_replaces_an_invalid_hoist_with_scripts_disabled() {
    invalid_script_free_leaf("tool", true, InvalidFixture::DisabledHoist);
}

#[test]
fn named_update_replaces_an_invalid_hoist_in_a_scope_with_scripts_disabled() {
    invalid_script_free_leaf("@scope/tool", true, InvalidFixture::DisabledHoist);
}

#[test]
fn named_update_keeps_a_valid_shared_sibling_of_an_invalid_leaf() {
    invalid_script_free_leaf("tool", true, InvalidFixture::SharedSibling);
}

#[test]
fn named_update_keeps_a_valid_shared_sibling_of_an_invalid_scoped_leaf() {
    invalid_script_free_leaf("@scope/tool", true, InvalidFixture::SharedSibling);
}

#[test]
fn named_update_keeps_a_valid_hoisted_sibling_of_an_invalid_leaf() {
    invalid_script_free_leaf("tool", true, InvalidFixture::HoistedSibling);
}

#[test]
fn named_update_keeps_a_valid_hoisted_sibling_of_an_invalid_scoped_leaf() {
    invalid_script_free_leaf("@scope/tool", true, InvalidFixture::HoistedSibling);
}

enum InvalidFixture {
    Single,
    Shared,
    SharedSibling,
    HoistedSibling,
    Broad,
    Hoist,
    Disabled,
    DisabledSibling,
    DisabledMissing,
    DisabledHoist,
    Hook,
    Sibling,
    SiblingHook,
    Older,
    OlderHook,
    OlderOwner,
    OlderOwnerHook,
    Missing,
    MissingHook,
}

fn invalid_script_free_leaf(name: &str, named: bool, fixture: InvalidFixture) {
    let older_owner = matches!(
        fixture,
        InvalidFixture::OlderOwner | InvalidFixture::OlderOwnerHook
    );
    let older = older_owner || matches!(fixture, InvalidFixture::Older | InvalidFixture::OlderHook);
    let hoist = matches!(
        fixture,
        InvalidFixture::Hoist | InvalidFixture::DisabledHoist
    );
    let broad = matches!(fixture, InvalidFixture::Broad);
    let shared_sibling = matches!(fixture, InvalidFixture::SharedSibling);
    let third = shared_sibling || matches!(fixture, InvalidFixture::HoistedSibling);
    let shared =
        third || older_owner || hoist || broad || matches!(fixture, InvalidFixture::Shared);
    let sibling = older
        || shared
        || matches!(
            fixture,
            InvalidFixture::Sibling | InvalidFixture::SiblingHook | InvalidFixture::DisabledSibling
        );
    let missing = matches!(
        fixture,
        InvalidFixture::Missing | InvalidFixture::MissingHook | InvalidFixture::DisabledMissing
    );
    let scripts = !matches!(
        fixture,
        InvalidFixture::Disabled
            | InvalidFixture::DisabledSibling
            | InvalidFixture::DisabledMissing
            | InvalidFixture::DisabledHoist
    );
    let hook = matches!(
        fixture,
        InvalidFixture::Hook
            | InvalidFixture::SiblingHook
            | InvalidFixture::MissingHook
            | InvalidFixture::OlderHook
            | InvalidFixture::OlderOwnerHook
    );
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut outer = json!({"name":"outer","version":"1.0.0","dependencies":{(name):"1"}});
    if sibling || missing {
        outer["dependencies"]["keep"] = json!("1");
    }
    if hoist {
        outer["dependencies"].as_object_mut().unwrap().remove(name);
    }
    let mut keep = json!({"name":"keep","version":"1.0.0"});
    if shared {
        let range = if broad { "*" } else { "1" };
        keep["dependencies"] = json!({(name):range});
    }
    if shared_sibling {
        outer["dependencies"]["third"] = json!("1");
    }
    if third {
        keep["dependencies"]["third"] = json!("1");
    }
    let offered = if older { "1.1.0" } else { "1.0.0" };
    let mut next = keep.clone();
    next["version"] = json!(offered);
    let mut registry = json!([outer, {"name":name,"version":"1.0.0"}, next]);
    let valid = json!({"name":"third","version":"1.0.0"});
    if third {
        registry.as_array_mut().unwrap().push(valid.clone());
    }
    let seed = |base: &Path| {
        let parent = modules(base).join("outer");
        write_package(&parent, &outer);
        fs::write(parent.join("local"), "outer").unwrap();
        let child = parent.join("node_modules").join(name);
        write_package(&child, &json!({"name":name,"version":"0.9.0"}));
        fs::write(child.join("local"), "child").unwrap();
        if third {
            let dir = parent.join("node_modules/third");
            write_package(&dir, &valid);
            fs::write(dir.join("local"), "third").unwrap();
        }
        if sibling {
            let dir = parent.join("node_modules/keep");
            write_package(&dir, &keep);
            fs::write(dir.join("local"), "keep").unwrap();
        }
    };
    let untouched = root.join("untouched");
    seed(&untouched);
    if hook {
        seed(root);
        return reject_unexpected_hook(
            root,
            registry,
            if missing || older { "keep" } else { name },
            named,
        );
    }
    let parent = modules(root).join("outer");
    let child = parent
        .join("node_modules")
        .join(name.split('/').collect::<PathBuf>());
    let current = json!({"name":"outer","version":"1.0.0","path":parent});
    let mut expected = json!({
        "added":0,"add":[],"removed":0,"remove":[],"funding":0,"audited":0,
        "changed":2,"change":[{"from":current,"to":current},{
            "from":{"name":name,"version":"0.9.0","path":child},
            "to":{"name":name,"version":"1.0.0","path":child}
        }]
    });
    let kept = parent.join("node_modules").join("keep");
    if missing {
        expected["added"] = json!(1);
        expected["add"] = json!([{"name":"keep","version":"1.0.0","path":kept}]);
    }
    if sibling && !named {
        let entry = json!({"name":"keep","version":"1.0.0","path":kept});
        let changes = expected["change"].as_array_mut().unwrap();
        changes.push(json!({"from":entry,"to":{"name":"keep","version":offered,"path":kept}}));
        if name.starts_with('@') {
            changes.swap(1, 2);
        }
        expected["changed"] = json!(3);
    }
    let prefix = root.join("prefix");
    let exercise = |oracle: Option<&Path>| {
        seed(root);
        for dry in [true, false] {
            let mut args = vec!["update", "--long", "--json"];
            if scripts {
                args.push("--ignore-scripts=false");
            }
            if named {
                args.push("outer");
            }
            if dry {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            // npm 12.2.3 returned both sibling orders for each of these
            // update-all graphs. The native report is deterministic.
            if oracle.is_some() && sibling && !named && report != expected {
                let mut alternate = expected.clone();
                alternate["change"].as_array_mut().unwrap().swap(1, 2);
                assert_eq!(report, alternate, "oracle={oracle:?}, dry={dry}");
            } else {
                assert_eq!(report, expected, "oracle={oracle:?}, dry={dry}");
            }
            if dry {
                compare_prefix(&prefix, &untouched.join("prefix"));
            }
        }
        if third {
            let dir = parent.join("node_modules/third");
            assert_eq!(version(&dir), "1.0.0");
            assert_eq!(fs::read_to_string(dir.join("local")).unwrap(), "third");
        }
        if sibling || missing {
            assert_eq!(version(&kept), if named { "1.0.0" } else { offered });
            if named && sibling {
                assert_eq!(fs::read_to_string(kept.join("local")).unwrap(), "keep");
            } else {
                assert!(!kept.join("local").exists());
            }
        }
        assert_eq!(version(&child), "1.0.0");
        assert!(!child.join("local").exists());
        assert!(!parent.join("local").exists());
    };
    exercise(None);
    if let Some(script) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let saved = root.join("mod-prefix");
        fs::rename(&prefix, &saved).unwrap();
        exercise(Some(Path::new(&script)));
        compare_prefix(&saved, &prefix);
    }
}

fn run_grouped_update(
    installed: &[&str],
    edges: &[(&str, &[&str])],
    additions: &[&str],
    newer: &[&str],
    scripts: bool,
    named: bool,
) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    // A retained direct util@2 forces a nested copy for util@1.
    let conflict = additions
        .iter()
        .any(|path| path.ends_with("/node_modules/util"));
    let manifest = |path: &str| {
        if conflict && path == "util" {
            return json!({"name":"util","version":"2.0.0"});
        }
        let name = path.rsplit("/node_modules/").next().unwrap();
        let mut pkg = json!({"name":name,"version":"1.0.0"});
        let children = edges
            .iter()
            .find_map(|(owner, children)| (*owner == name).then_some(*children))
            .unwrap_or(if name == "outer" { installed } else { &[] });
        for child in children {
            pkg["dependencies"][*child] = if conflict && name == "outer" && *child == "util" {
                json!("2")
            } else {
                json!("1")
            };
        }
        pkg
    };
    let mut seen = std::collections::BTreeSet::new();
    let registry = Value::Array(
        std::iter::once("outer")
            .chain(installed.iter().copied())
            .chain(additions.iter().copied())
            .map(|path| {
                let mut pkg = manifest(path);
                if newer.contains(&path) {
                    pkg["version"] = json!("1.1.0");
                }
                pkg
            })
            .filter(|pkg| seen.insert((pkg["name"].to_string(), pkg["version"].to_string())))
            .collect(),
    );
    let seed = |base: &Path| {
        let parent = modules(base).join("outer");
        write_package(&parent, &manifest("outer"));
        fs::write(parent.join("local"), "outer").unwrap();
        for name in installed {
            let dir = parent.join("node_modules").join(name);
            write_package(&dir, &manifest(name));
            fs::write(dir.join("local"), *name).unwrap();
        }
    };
    let untouched = root.join("untouched");
    seed(&untouched);
    let exercise = |oracle: Option<&Path>| {
        seed(root);
        let parent = modules(root).join("outer");
        let nested = parent.join("node_modules");
        let entries: Vec<_> = additions
            .iter()
            .map(|path| {
                let name = path.rsplit("/node_modules/").next().unwrap();
                let target = nested.join(path.split('/').collect::<PathBuf>());
                json!({"name":name,"version":"1.0.0","path":target})
            })
            .collect();
        let outer = json!({"name":"outer","version":"1.0.0","path":parent});
        let mut changes = vec![json!({"from":outer,"to":outer})];
        if !named {
            for name in installed {
                let target = nested.join(name.split('/').collect::<PathBuf>());
                let child = json!({"name":name,"version":"1.0.0","path":target});
                let mut updated = child.clone();
                if newer.contains(name) {
                    updated["version"] = json!("1.1.0");
                }
                changes.push(json!({"from":child,"to":updated}));
            }
        }
        let expected = json!({
            "added":entries.len(),"add":entries, "removed":0,"remove":[],
            "changed":changes.len(),"change":changes,"audited":0,"funding":0
        });
        for preview in [true, false] {
            let mut args = vec!["update", "--long", "--json"];
            if named {
                args.push("outer");
            }
            if scripts {
                args.push("--ignore-scripts=false");
            }
            if preview {
                args.push("--dry-run");
            }
            let out = invoke(root, &registry, &args, true, oracle);
            assert!(out.status.success(), "{out:?}");
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            // npm 12.2.3 visited the retained owner and upgraded hoist
            // in either order with or without third. Native preview and
            // write must both follow the same fixed order.
            if oracle.is_some()
                && !named
                && installed == ["tool", "keep"]
                && (additions.is_empty() || additions == ["third"])
                && newer == ["keep"]
                && report != expected
            {
                let mut alternate = expected.clone();
                alternate["change"].as_array_mut().unwrap().swap(1, 2);
                assert_eq!(report, alternate, "oracle={oracle:?}, preview={preview}");
            } else if oracle.is_some()
                && named
                && scripts
                && ((additions == PRIVATE_COPIES && installed == ["keep", "other", "util"])
                    || (additions == SCOPED_PRIVATE_COPIES
                        && installed == ["@scope/keep", "@scope/other", "util"]))
                && newer.is_empty()
                && report != expected
            {
                // npm loads the owners in either order. Compare both
                // complete paths even though name and version coincide.
                let mut alternate = expected.clone();
                alternate["add"].as_array_mut().unwrap().swap(0, 1);
                assert_eq!(report, alternate, "oracle={oracle:?}, preview={preview}");
            } else {
                assert_eq!(report, expected, "oracle={oracle:?}, preview={preview}");
            }
            if preview {
                compare_prefix(&prefix, &untouched.join("prefix"));
            }
        }
        assert!(!parent.join("local").exists());
        for name in installed {
            let expected_version = if !named && newer.contains(name) {
                json!("1.1.0")
            } else {
                manifest(name)["version"].clone()
            };
            assert_eq!(version(&nested.join(name)), expected_version);
            let edit = nested.join(name).join("local");
            if named {
                assert_eq!(fs::read_to_string(edit).unwrap(), *name);
            } else {
                assert!(!edit.exists());
            }
        }
        for name in additions {
            assert_eq!(version(&nested.join(name)), "1.0.0");
            let children = format!("{name}/node_modules/");
            assert_eq!(
                nested.join(name).join("node_modules").exists(),
                additions.iter().any(|path| path.starts_with(&children)),
            );
        }
    };
    exercise(None);
    if let Some(script) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let saved = root.join("mod-prefix");
        fs::rename(&prefix, &saved).unwrap();
        exercise(Some(Path::new(&script)));
        compare_prefix(&saved, &prefix);
    }
}
