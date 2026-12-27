use modpkg_arborist::{timing::listen, Arborist, Error, ReifyOptions};
use serde_json::json;

#[test]
fn failed_resolution_finishes_all_active_phases() {
    let (tx, rx) = std::sync::mpsc::channel();
    let guard = listen(move |name, _| tx.send(name.to_owned()).unwrap());
    let result = Arborist::build_ideal_tree(json!({"dependencies":{"a":"1"}}), |_| {
        Err(Error::new("ENOTFOUND", "a"))
    });
    assert!(result.is_err());
    drop(guard);
    assert_eq!(
        rx.try_iter().collect::<Vec<_>>(),
        [
            "idealTree:init",
            "idealTree:#root",
            "idealTree:buildDeps",
            "idealTree"
        ]
    );
}

// npm/cli workspaces/arborist/lib/arborist/rebuild.js only starts a batch
// timer for a nonempty queue. A skipped or blocked command has no node span.
#[test]
fn build_reports_only_dispatched_scripts_and_bins() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path();
    let dir = project.join("node_modules/tool");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        project.join("package.json"),
        r#"{"name":"app","dependencies":{"tool":"1"}}"#,
    )
    .unwrap();
    let package = json!({
        "name":"tool", "version":"1.0.0",
        "bin":{"tool":"cli.js"}, "scripts":{"install":"node cli.js"}
    });
    fs::write(dir.join("package.json"), package.to_string()).unwrap();
    fs::write(dir.join("cli.js"), "#!/usr/bin/env node\n").unwrap();

    let run = |approved, ignore_scripts, no_bin_links| {
        let arb = Arborist::new(project).with_allow_all_scripts(approved);
        let (tx, rx) = std::sync::mpsc::channel();
        let guard = listen(move |name, _| tx.send(name.to_owned()).unwrap());
        let options = ReifyOptions {
            ignore_scripts,
            no_bin_links,
            ..Default::default()
        };
        arb.rebuild(options, &[]).unwrap();
        drop(guard);
        rx.try_iter().collect::<Vec<_>>()
    };
    assert!(run(true, true, true).is_empty());
    assert_eq!(
        run(false, false, true),
        ["build:queue", "build:deps", "build"]
    );
    assert_eq!(
        run(true, false, false),
        [
            "build:queue",
            "build:link:node_modules/tool",
            "build:link",
            "build:run:install:node_modules/tool",
            "build:run:install",
            "build:deps",
            "build"
        ]
    );
}

#[test]
fn user_request_timing_ends_before_dependency_resolution() {
    let project = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("package.json"), r#"{"name":"app"}"#).unwrap();
    let arb = Arborist::new(project.path());
    let (tx, rx) = std::sync::mpsc::channel();
    let _guard = listen(move |name, _| {
        if name == "idealTree:userRequests" {
            tx.send(()).unwrap();
        }
    });
    arb.build_ideal_tree_from_disk(&[], |_| panic!("empty project"))
        .unwrap();
    assert!(rx.try_recv().is_err());
    arb.build_ideal_tree_from_disk(&["abbrev".into()], |edge| {
        rx.try_recv().expect("request finished before fetch");
        Ok(json!({"name":edge.name,"version":"1.1.1"}))
    })
    .unwrap();
    assert!(rx.try_recv().is_err());
    let result = arb
        .with_removal("abbrev@1")
        .build_ideal_tree_from_disk(&[], |_| panic!("invalid removal"));
    assert_eq!(result.unwrap_err().code, "ERMARGS");
    rx.try_recv().expect("failed request also finished");
}
