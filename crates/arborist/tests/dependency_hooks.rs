//! Port of npm/cli workspaces/arborist/test/arborist/reify.js,
//! "runs dependencies script if tree changes". All scripts run only shell
//! builtins and write to a disposable test project.
use modpkg_arborist::{Arborist, Error, Node, ReifyOptions, Tree};
use serde_json::{json, Value};
use std::{fs, path::Path};

const EVENTS: [&str; 3] = ["predependencies", "dependencies", "postdependencies"];

fn observe_hooks() -> (
    modpkg_arborist::timing::Guard,
    std::sync::mpsc::Receiver<String>,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    let guard = modpkg_arborist::timing::listen(move |phase, _| {
        if let Some(event) = phase.strip_prefix("reify:run:") {
            tx.send(event.to_owned()).unwrap();
        }
    });
    (guard, rx)
}

fn project() -> Value {
    let mut root = json!({"name":"root","version":"1.0.0","dependencies":{"abbrev":"^1.1.1"}});
    for event in EVENTS {
        root["scripts"][event] = format!("echo {event} >> events").into();
    }
    root
}
fn plan(arb: &Arborist, root: &Value) -> Tree {
    fs::write(arb.path.join("package.json"), root.to_string()).unwrap();
    arb.build_ideal_tree_at(root.clone(),None,&[],|edge|{
        Ok(json!({"name":edge.name,"version":"1.1.1","resolved":"https://registry.example/fixture.tgz","integrity":"sha512-fixture"}))
    }).unwrap()
}
fn unpack(node: &Node, dest: &Path) -> Result<(), Error> {
    fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
    Ok(())
}
fn events(arb: &Arborist) -> Vec<String> {
    let path = arb.path.join("events");
    let log = fs::read_to_string(&path).unwrap();
    fs::remove_file(path).unwrap();
    log.lines().map(|line| line.trim().to_owned()).collect()
}

#[test]
fn runs_dependencies_script_if_tree_changes() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let mut root = project();
    for (step, run) in [(0, true), (1, false), (2, true), (3, true), (4, false)] {
        if step == 2 {
            root["dependencies"]["once"] = "^1.1.1".into();
        }
        if step == 3 {
            root["dependencies"] = json!({});
        }
        let tree = plan(&arb, &root);
        let (_guard, timed) = observe_hooks();
        arb.reify_incremental(tree, Default::default(), unpack)
            .unwrap();
        if run {
            assert_eq!(timed.try_iter().collect::<Vec<_>>(), EVENTS);
            assert_eq!(events(&arb), EVENTS);
        } else {
            assert!(timed.try_recv().is_err());
            assert!(!dir.path().join("events").exists());
        }
    }
}

#[test]
fn clean_replay_runs_dependency_hooks_between_preinstall_and_install() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let mut root = project();
    for event in ["preinstall", "install", "postinstall"] {
        root["scripts"][event] = format!("echo {event} >> events").into();
    }
    let tree = plan(&arb, &root);
    fs::write(
        dir.path().join("package-lock.json"),
        tree.lockfile_v3().unwrap().to_string(),
    )
    .unwrap();
    for ignore in [false, false, true] {
        let options = ReifyOptions {
            ignore_scripts: ignore,
            run_root_scripts: true,
            ..Default::default()
        };
        let (_guard, timed) = observe_hooks();
        arb.reify_with_options(options, unpack).unwrap();
        if ignore {
            assert!(timed.try_recv().is_err());
            assert!(!dir.path().join("events").exists());
        } else {
            assert_eq!(timed.try_iter().collect::<Vec<_>>(), EVENTS);
            assert_eq!(
                events(&arb),
                [
                    "preinstall",
                    "predependencies",
                    "dependencies",
                    "postdependencies",
                    "install",
                    "postinstall"
                ]
            );
        }
    }
}

#[test]
fn strict_script_failure_precedes_dependency_hooks() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let tree = plan(&arb, &project());
    let strict = ReifyOptions {
        strict_allow_scripts: true,
        ..Default::default()
    };
    let error = arb
        .reify_incremental(tree, strict, |node, dest| {
            let mut pkg = node.package.clone();
            pkg["scripts"]["install"] = "echo blocked >> events".into();
            fs::write(dest.join("package.json"), pkg.to_string()).unwrap();
            Ok(())
        })
        .unwrap_err();
    assert_eq!(error.code, "ESTRICTALLOWSCRIPTS");
    assert!(!dir.path().join("events").exists());
}

#[test]
fn dependency_script_failure_stops_later_phases() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let mut root = project();
    root["scripts"]["dependencies"] = "exit 8".into();
    let (_guard, timed) = observe_hooks();
    let error = arb
        .reify_incremental(plan(&arb, &root), Default::default(), unpack)
        .unwrap_err();
    assert_eq!(error.code, "ELIFECYCLE");
    assert_eq!(
        timed.try_iter().collect::<Vec<_>>(),
        ["predependencies", "dependencies"]
    );
    assert_eq!(events(&arb), ["predependencies"]);
}

#[cfg(unix)]
#[test]
fn unchanged_link_is_not_a_dependency_change() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let mut root = project();
    root["dependencies"] = json!({"app":"file:app"});
    fs::create_dir(dir.path().join("app")).unwrap();
    fs::write(
        dir.path().join("app/package.json"),
        r#"{"name":"app","version":"1.0.0"}"#,
    )
    .unwrap();
    for first in [true, false] {
        let tree = plan(&arb, &root);
        arb.reify_incremental(tree, Default::default(), |_, _| panic!())
            .unwrap();
        if first {
            assert_eq!(events(&arb), EVENTS);
        } else {
            assert!(!dir.path().join("events").exists());
        }
    }
}
