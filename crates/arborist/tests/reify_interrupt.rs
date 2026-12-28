//! npm/cli workspaces/arborist/test/arborist/reify.js:1846,1861.
//! Forward SIGINT through the event adapter, never signal the test process.
use modpkg_arborist::{
    signal_handling::{ReifyStep, SignalHandling},
    Arborist, Shrinkwrap,
};
use serde_json::json;
use std::{fs, sync::Mutex};

fn interrupted(upgrade: bool) {
    use ReifyStep::*;
    for stop in [Prepare, Stage, Plan, Extract, Link, Build, Committed] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let modules = root.join("node_modules");
        let pkg = modules.join("abbrev/package.json");
        let hidden = modules.join(".package-lock.json");
        let host = json!({"name":"root","dependencies":{"abbrev":"1.1.1"}});
        fs::write(root.join("package.json"), host.to_string()).unwrap();
        let old = r#"{"name":"abbrev","version":"0.0.0"}"#;
        if upgrade {
            fs::create_dir_all(pkg.parent().unwrap()).unwrap();
            fs::write(&pkg, old).unwrap();
            fs::write(&hidden, "{}\n").unwrap();
        }
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{"":host,"node_modules/abbrev":{
                "version":"1.1.1","resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz",
                "integrity":"sha1-2jmj7l5rSw0yVb/vlWAYkK/YBwk="
            }}
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let mut events = SignalHandling::default();
        let (tx, rx) = std::sync::mpsc::channel();
        events.load(move |signal| tx.send(signal.to_owned()).unwrap());
        let events = Mutex::new((events, rx));
        let arb = Arborist::new(root).with_reify_checkpoint(move |step| {
            if step == stop {
                let mut events = events.lock().unwrap();
                events.0.dispatch("SIGINT", false);
                match events.1.try_recv().unwrap().as_str() {
                    "SIGINT" => Some("SIGINT"),
                    other => panic!("unexpected signal: {other}"),
                }
            } else {
                None
            }
        });
        let installed = r#"{"name":"abbrev","version":"1.1.1"}"#;
        let err = arb
            .reify_incremental(tree, Default::default(), |_, dir| {
                fs::create_dir_all(dir).unwrap();
                fs::write(dir.join("package.json"), installed).unwrap();
                Ok(())
            })
            .err()
            .unwrap();
        assert_eq!(err.code, "SIGINT", "{stop:?}: {err}");
        assert_eq!(err.message, "process terminated");
        if stop == Committed {
            assert_eq!(fs::read_to_string(&pkg).unwrap(), installed);
            assert!(hidden.is_file());
        } else if upgrade {
            assert_eq!(fs::read_to_string(&pkg).unwrap(), old);
            assert_eq!(fs::read_to_string(&hidden).unwrap(), "{}\n");
        } else {
            assert!(!modules.exists(), "{stop:?}");
        }
        for entry in fs::read_dir(root).unwrap() {
            let name = entry.unwrap().file_name();
            assert!(!name.to_string_lossy().starts_with(".modpkg-"));
        }
    }
}

#[test]
fn clean_install() {
    interrupted(false);
}

#[test]
fn upgrade_install() {
    interrupted(true);
}

#[test]
fn interrupt_during_successful_owner_hook_stops_the_next_hook() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = json!({"name":"root", "version":"1.0.0", "scripts":{
        "postinstall":"echo done > ran",
        "prepare":"echo unexpected > later"
    }});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    let marker = root.join("ran");
    let arb = Arborist::new(root).with_reify_checkpoint(move |step| {
        (step == ReifyStep::Committed && marker.exists()).then_some("SIGINT")
    });
    let options = modpkg_arborist::ReifyOptions {
        run_root_scripts: true,
        ignore_scripts: false,
        ..Default::default()
    };
    let error = arb.run_root_postinstall(options).unwrap_err();
    assert_eq!(error.code, "SIGINT");
    assert!(root.join("ran").is_file());
    assert!(!root.join("later").exists());
}
