//! Direct ports of npm/cli workspaces/arborist/test/arborist/rebuild.js.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn manifest(path: &Path, pkg: &Value) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
}

fn arb(root: &Path) -> Arborist {
    Arborist::new(root).with_allow_all_scripts(true)
}

#[test]
fn dependency_flags_and_script_results() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(
        root,
        &json!({"devDependencies":{"devdep":"1.0.0"},"optionalDependencies":{"optdep":"1.0.0"}}),
    );
    fs::write(
        root.join("env.js"),
        r#"const output = Object.keys(process.env).sort()
            .filter(k => process.env[k] === '1' && /^npm_package_(dev|optional)/.test(k))
            .join('\n')
        require('fs').writeFileSync('env', output)
        console.log(output)
        console.error('stderr')"#,
    )
    .unwrap();
    let cases = [
        ("devdep", "npm_package_dev"),
        ("devopt", "npm_package_dev_optional"),
        ("opt-and-dev", "npm_package_dev\nnpm_package_optional"),
        ("optdep", "npm_package_optional"),
    ];
    let command = "node ../../env.js";
    let mut expected = Vec::new();
    let mut events = Vec::new();
    for (name, stdout) in cases {
        let mut pkg = json!({"name":name,"version":"1.0.0","scripts":{"postinstall":command}});
        if name == "devdep" || name == "optdep" {
            pkg["dependencies"] = json!({"devopt":""});
        }
        if name == "devdep" {
            pkg["optionalDependencies"] = json!({"opt-and-dev":""});
        }
        let loc = format!("node_modules/{name}");
        manifest(&root.join(&loc), &pkg);
        let id = format!("{name}@1.0.0");
        pkg["_id"] = id.clone().into();
        expected.push(json!({
            "pkg":pkg,"location":loc,"event":"postinstall","cmd":command,"inherit":false,
            "code":0,"signal":null,"stdout":stdout,"stderr":"stderr"
        }));
        events.push(json!(["info", "run", id, "postinstall", loc, command]));
        events.push(json!(["info","run",id,"postinstall",{"code":0,"signal":null}]));
    }
    let report = arb(root)
        .rebuild_handling_optional(Default::default())
        .unwrap();
    assert_eq!(report.script_results, expected);
    assert_eq!(report.run_log, events);
    for (name, flags) in cases {
        let file = root.join("node_modules").join(name).join("env");
        assert_eq!(fs::read_to_string(file).unwrap(), flags);
    }
}

#[test]
fn foreground_hooks_are_serial_and_inherit_stdio() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, &json!({"dependencies":{"a":"","b":""}}));
    let events = ["preinstall", "install", "postinstall"];
    for name in ["a", "b"] {
        let mut pkg = json!({"name":name,"version":"1.2.3","scripts":{}});
        for event in events {
            pkg["scripts"][event] = json!(format!("node ../../run.js {name} {event}"));
        }
        manifest(&root.join("node_modules").join(name), &pkg);
    }
    fs::write(
        root.join("run.js"),
        r#"const fs = require('fs')
        const id = process.argv.slice(2).join(' ')
        const log = text => fs.appendFileSync('../../trace', id + ' ' + text + '\n')
        log('start')
        setTimeout(() => log('finish'), 10)"#,
    )
    .unwrap();
    let report = arb(root)
        .with_script_options(Default::default(), None, true)
        .rebuild(Default::default(), &[])
        .unwrap();
    let mut expected = String::new();
    for event in events {
        for name in ["a", "b"] {
            expected.push_str(&format!("{name} {event} start\n{name} {event} finish\n"));
        }
    }
    assert_eq!(fs::read_to_string(root.join("trace")).unwrap(), expected);
    assert_eq!(report.script_results.len(), 6);
    for result in report.script_results {
        assert_eq!(result["inherit"], true);
    }
}

#[test]
fn optional_exit_status_is_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let loc = "node_modules/optdep";
    let path = root.join(loc);
    manifest(root, &json!({"optionalDependencies":{"optdep":"1"}}));
    manifest(
        &path,
        &json!({"name":"optdep","version":"1.2.3","scripts":{"preinstall":"exit 1"}}),
    );
    let report = arb(root)
        .rebuild_handling_optional(Default::default())
        .unwrap();
    let real = path.canonicalize().unwrap();
    assert_eq!(
        report.run_log,
        [
            json!(["info", "run", "optdep@1.2.3", "preinstall", loc, "exit 1"]),
            json!(["info","run","optdep@1.2.3","preinstall",{"code":1,"signal":null}]),
            json!(["verbose", "reify", "failed optional dependency", real]),
            json!(["silly", "reify", "mark", "deleted", [real]])
        ]
    );
    assert!(report.script_results.is_empty());
    assert!(path.join("package.json").exists());
    let err = arb(root).rebuild(Default::default(), &[]).unwrap_err();
    assert_eq!(err.code, "ELIFECYCLE");
}

fn symlink(target: &Path, path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, path).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target, path).unwrap();
}

fn linked(root: &Path, name: &str, pkg: &Value) {
    let target = root.join(name);
    manifest(&target, pkg);
    symlink(&target, &root.join("node_modules").join(name));
}

fn member() -> Value {
    json!({"name":"a","version":"1.0.0","bin":"./foo","scripts":{"prepare":"exit 0"}})
}

#[test]
fn workspace_prepare_creates_bin_before_linking() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, &json!({"name":"project","workspaces":["a","b"]}));
    let mut a = member();
    a["scripts"]["prepare"] = json!("node -e \"require('fs').writeFileSync('foo', '')\"");
    linked(root, "a", &a);
    let b = json!({"name":"b","scripts":{"prepare":"exit 0"}});
    linked(root, "b", &b);
    let report = arb(root).rebuild(Default::default(), &[]).unwrap();
    assert_eq!(
        report.scripts_run,
        [
            ("node_modules/a".to_owned(), "prepare".to_owned()),
            ("node_modules/b".to_owned(), "prepare".to_owned()),
        ]
    );
    // npm/cli 7acc3775 rebuild.js #runScripts logs the physical
    // location, even when both entries came from the link queue.
    assert_eq!(report.run_log[0][4], "a");
    assert_eq!(report.run_log[2][4], "b");
    assert_eq!(report.script_results[0]["location"], "a");
    assert_eq!(report.script_results[1]["location"], "b");
    assert!(root.join("node_modules/a/foo").is_file());
    assert!(root.join("node_modules/.bin/a").is_file());
}

#[test]
fn workspace_bin_links_false() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, &json!({"name":"project","workspaces":["a"]}));
    linked(root, "a", &member());
    fs::write(root.join("a/foo"), "foo").unwrap();
    let options = ReifyOptions {
        no_bin_links: true,
        ..Default::default()
    };
    let report = arb(root).rebuild(options, &[]).unwrap();
    assert_eq!(
        report.scripts_run,
        [("node_modules/a".to_owned(), "prepare".to_owned())]
    );
    assert!(!root.join("node_modules/.bin/a").exists());
}

#[test]
fn linked_deps() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"project","dependencies":{"a":"file:./a"}});
    manifest(root, &pkg);
    linked(root, "a", &member());
    fs::write(root.join("a/foo"), "foo").unwrap();
    let report = arb(root).rebuild(Default::default(), &[]).unwrap();
    assert_eq!(
        report.scripts_run,
        [("node_modules/a".to_owned(), "prepare".to_owned())]
    );
    assert!(root.join("node_modules/.bin/a").is_file());
}

#[test]
fn only_rebuild_for_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(
        root,
        &json!({"workspaces":["packages/*"],"dependencies":{"inroot":"*"}}),
    );
    manifest(
        &root.join("node_modules/inroot"),
        &json!({"name":"inroot","version":"1.2.3","scripts":{"install":"exit 1"}}),
    );
    for name in ["a", "b"] {
        let dep = format!("{name}dep");
        let target = root.join("packages").join(name);
        manifest(
            &target,
            &json!({"name":name,"version":"1.2.3","dependencies":{(dep.clone()):"*"}}),
        );
        symlink(&target, &root.join("node_modules").join(name));
        let pkg = root.join("node_modules").join(&dep);
        let cmd = format!("node {dep}.js");
        manifest(
            &pkg,
            &json!({"name":dep,"version":"1.2.3","scripts":{"install":cmd}}),
        );
        fs::write(
            pkg.join(format!("{dep}.js")),
            format!("require('fs').writeFileSync('{dep}.txt', '{dep}')"),
        )
        .unwrap();
    }
    let report = arb(root)
        .rebuild_workspaces(Default::default(), &["a"], false)
        .unwrap();
    assert_eq!(
        report.scripts_run,
        [("node_modules/adep".to_owned(), "install".to_owned())]
    );
    let file = root.join("node_modules/adep/adep.txt");
    assert_eq!(fs::read_to_string(file).unwrap(), "adep");
    assert!(!root.join("node_modules/bdep/bdep.txt").exists());
}

#[test]
fn no_workspaces_rebuilds_only_the_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let name = "no-workspaces-powered-project";
    manifest(
        root,
        &json!({"name":name,"workspaces":["a","b"],"bin":"./foo","scripts":{"install":"exit 0"}}),
    );
    let mut a = member();
    a["scripts"]["prepare"] = json!("node -e \"require('fs').writeFileSync('foo', '')\"");
    linked(root, "a", &a);
    let b = json!({"name":"b","scripts":{"prepare":"exit 0"}});
    linked(root, "b", &b);
    let report = arb(root)
        .rebuild_workspaces(Default::default(), &[], true)
        .unwrap();
    assert_eq!(report.scripts_run, [(String::new(), "install".to_owned())]);
    assert_eq!(report.script_results[0]["pkg"]["name"], name);
    assert!(!root.join("a/foo").exists());
}

// The source fixtures at :1783 and :2136 link to a sibling outside the
// project. Keep coverage of the same event semantics inside the trusted
// root, and separately assert that external projects remain off limits.
#[test]
fn linked_postinstall_runs_once_or_is_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, &json!({"dependencies":{"foo":"file:./foo"}}));
    linked(
        root,
        "foo",
        &json!({"name":"foo","version":"1.0.0","scripts":{"postinstall":"echo ok"}}),
    );
    let report = arb(root).rebuild(Default::default(), &[]).unwrap();
    assert_eq!(
        report.scripts_run,
        [("node_modules/foo".to_owned(), "postinstall".to_owned())]
    );
    let options = ReifyOptions {
        ignore_scripts: true,
        ..Default::default()
    };
    let skipped = arb(root).rebuild(options, &[]).unwrap();
    assert!(skipped.scripts_run.is_empty());
}

#[test]
fn external_link_stays_outside_rebuild() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    let target = tmp.path().join("foo");
    manifest(&project, &json!({"dependencies":{"foo":"file:../foo"}}));
    manifest(
        &target,
        &json!({"name":"foo","version":"1.0.0","scripts":{"postinstall":"echo ran > marker"}}),
    );
    symlink(&target, &project.join("node_modules/foo"));
    let err = arb(&project).rebuild(Default::default(), &[]).unwrap_err();
    assert_eq!(err.code, "EINVALIDLOCATION");
    assert!(!target.join("marker").exists());
}

// npm/cli 7acc3775 lib/arborist/rebuild.js rebuild() early return.
// Extraction and identity checks still run when there is no build queue.
#[test]
fn disabled_install_queues_still_check_and_publish_payloads() {
    use std::{cell::Cell, rc::Rc};

    for valid in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let project = json!({"name":"project","dependencies":{"lib":"1"}});
        manifest(root, &project);
        let tree = Arborist::build_ideal_tree(project, |_| {
            Ok(json!({
                "name":"lib","version":"1.0.0","hasInstallScript":true,
                "resolved":"https://registry.example/lib/-/lib-1.0.0.tgz",
                "integrity":"sha512-fixture","bin":{"lib":"bin.js"}
            }))
        })
        .unwrap();
        let options = ReifyOptions {
            ignore_scripts: true,
            no_bin_links: true,
            ..Default::default()
        };
        let queued = Rc::new(Cell::new(false));
        let observed = queued.clone();
        let _guard = modpkg_arborist::timing::listen(move |name, _| {
            if name == "build:queue" {
                observed.set(true);
            }
        });
        let result = arb(root).reify_tree(tree, options, |node, path| {
            let mut pkg = node.package.clone();
            if !valid {
                pkg["version"] = json!("2.0.0");
            }
            pkg["scripts"] = json!({"install":"node -e \"process.exit(9)\""});
            manifest(path, &pkg);
            fs::write(path.join("bin.js"), "").unwrap();
            Ok(())
        });
        assert!(!queued.get());
        assert!(!root.join("node_modules/.bin/lib").exists());
        assert!(!root.join("node_modules/.bin/lib.cmd").exists());
        let installed = root.join("node_modules/lib/package.json");
        if valid {
            result.unwrap();
            assert!(installed.is_file());
            assert!(root.join("node_modules/.package-lock.json").is_file());
        } else {
            assert_eq!(result.unwrap_err().code, "EINVALIDPACKAGEDATA");
            assert!(!installed.exists());
        }
    }
}
