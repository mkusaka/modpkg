//! Native build matrices from npm/cli workspaces/arborist/test/arborist/rebuild.js.
#[path = "../../../tests/support/native_stub.rs"]
mod native;
use super::{Arborist, RebuildReport, ReifyOptions, Selection};
use serde_json::json;
use std::{fs, path::Path};

fn fixture(spec: &str, disabled: bool) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let project = json!({"name":"project","dependencies":{"dep":spec}});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    let dep = root.join("node_modules/dep");
    fs::create_dir_all(&dep).unwrap();
    let mut pkg = json!({"name":"dep","version":"1.0.0"});
    if disabled {
        pkg["gypfile"] = false.into();
    }
    fs::write(dep.join("package.json"), pkg.to_string()).unwrap();
    native::native_stub(&dep);

    // Registry approvals require a public lock, not a package's self-reported
    // identity or a hidden install snapshot. Pin the actual fixture payload.
    // The local node-gyp shim belongs to the runner, not the package.
    let options = modpkg_pacote::dir::Options {
        ignore_scripts: true,
        packlist: Some(&|_, _, _| {
            Ok(vec![
                "package.json".into(),
                "binding.gyp".into(),
                "probe.cjs".into(),
            ])
        }),
        ..Default::default()
    };
    let archive = modpkg_pacote::DirFetcher::open(&dep, "dep@1.0.0", options)
        .unwrap()
        .tarball()
        .unwrap();
    let integrity = modpkg_ssri::from_data(&archive, "sha512").unwrap();
    let lock = json!({
        "name":"project",
        "lockfileVersion":3,
        "packages":{"":project,"node_modules/dep":{
            "version":"1.0.0",
            "resolved":"https://registry.npmjs.org/dep/-/dep-1.0.0.tgz",
            "integrity":integrity.to_string()
        }}
    });
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    temp
}

fn assert_runs(root: &Path, report: &RebuildReport, expected: bool) {
    let dep = root.join("node_modules/dep");
    assert_eq!(report.scripts_run.len(), usize::from(expected));
    assert_eq!(report.script_results.len(), usize::from(expected));
    if expected {
        let result = &report.script_results[0];
        assert_eq!(result["event"], "install");
        assert_eq!(result["pkg"]["scripts"]["install"], "node-gyp rebuild");
        native::assert_native(&dep);
        let read = |file| -> serde_json::Value {
            serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
        };
        let lock = read(root.join("package-lock.json"));
        let probe = read(dep.join("probe.json"));
        for key in ["resolved", "integrity"] {
            assert_eq!(probe["pkg"][key], lock["packages"]["node_modules/dep"][key]);
        }
    } else {
        assert!(!dep.join("probe.json").exists());
    }
}

#[test]
fn strict_native_review_and_overrides() {
    for (name, decision, expected) in [
        ("allowed", Some(true), true),
        ("denied", Some(false), false),
        ("ignored", None, false),
        ("dangerous override", None, true),
        ("gypfile disabled", None, false),
    ] {
        let temp = fixture("1", name == "gypfile disabled");
        let mut arb =
            Arborist::new(temp.path()).with_allow_all_scripts(name == "dangerous override");
        if let Some(value) = decision {
            arb = arb.with_script_policy(json!({"dep":value}));
        }
        let options = ReifyOptions {
            strict_allow_scripts: true,
            ignore_scripts: name == "ignored",
            ..Default::default()
        };
        let report = arb.rebuild(options, &[]).unwrap();
        assert_runs(temp.path(), &report, expected);
    }
}

#[test]
fn strict_and_default_native_inference() {
    for approved in [false, true] {
        for strict in [false, true] {
            let temp = fixture("*", true);
            let mut arb = Arborist::new(temp.path());
            if approved {
                arb = arb.with_script_policy(json!({"dep":true}));
            }
            // Lock metadata omits gypfile even if the manifest disables it.
            let mut tree = arb.load_actual().unwrap();
            let mut dep = tree.inventory.delete("node_modules/dep").unwrap();
            assert_eq!(dep.package["gypfile"], false);
            dep.package.as_object_mut().unwrap().remove("gypfile");
            tree.inventory.add(dep);
            let options = ReifyOptions {
                strict_allow_scripts: strict,
                ..Default::default()
            };
            let result =
                arb.rebuild_from_actual(options, Selection::default(), |_, _| true, |_| Ok(tree));
            if strict && !approved {
                let err = result.unwrap_err();
                assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
                assert!(err.message.contains("install: node-gyp rebuild"), "{err}");
                assert!(!temp.path().join("node_modules/dep/probe.json").exists());
            } else {
                assert_runs(temp.path(), &result.unwrap(), approved);
            }
        }
    }
}

#[test]
fn approved_native_after_manifest_removal() {
    let temp = fixture("1", false);
    let root = temp.path();
    let hidden = json!({
        "name":"project",
        "lockfileVersion":3,
        "packages":{"node_modules/dep":{
            "version":"1.0.0",
            "resolved":"https://registry.npmjs.org/dep/-/dep-1.0.0.tgz"
        }}
    });
    fs::write(
        root.join("node_modules/.package-lock.json"),
        hidden.to_string(),
    )
    .unwrap();
    let arb = Arborist::new(root).with_script_policy(json!({"dep":true}));
    let tree = arb.load_actual().unwrap();
    let path = root.join("node_modules/dep/package.json");
    fs::remove_file(&path).unwrap();
    let options = ReifyOptions {
        strict_allow_scripts: true,
        ..Default::default()
    };
    let report = arb
        .rebuild_from_actual(options, Selection::default(), |_, _| true, |_| Ok(tree))
        .unwrap();
    assert_runs(root, &report, true);
    assert!(!path.exists());
}

#[test]
fn strict_native_after_manifest_damage() {
    for approved in [false, true] {
        let temp = fixture("1", false);
        let root = temp.path();
        let mut arb = Arborist::new(root);
        if approved {
            arb = arb.with_script_policy(json!({"dep":true}));
        }
        let tree = arb.load_actual().unwrap();
        let path = root.join("node_modules/dep/package.json");
        fs::write(&path, "{").unwrap();
        let options = ReifyOptions {
            strict_allow_scripts: true,
            ..Default::default()
        };
        let result =
            arb.rebuild_from_actual(options, Selection::default(), |_, _| true, |_| Ok(tree));
        if approved {
            assert_runs(root, &result.unwrap(), true);
        } else {
            let err = result.unwrap_err();
            assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
            assert!(
                err.message
                    .contains("dep@1.0.0 (install: node-gyp rebuild)"),
                "{err}"
            );
            assert!(!root.join("node_modules/dep/probe.json").exists());
        }
        assert_eq!(fs::read_to_string(path).unwrap(), "{");
    }
}

fn locked_project() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let project = json!({
        "name":"project","version":"1.0.0","dependencies":{"dep":"1.0.0"}
    });
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    let lock = json!({
        "name":"project","version":"1.0.0","lockfileVersion":3,
        "packages":{"":project,"node_modules/dep":{
            "version":"1.0.0",
            "resolved":"https://registry.npmjs.org/dep/-/dep-1.0.0.tgz",
            "integrity":"sha1-2jmj7l5rSw0yVb/vlWAYkK/YBwk="
        }}
    });
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    temp
}

fn malformed_native(decision: Option<bool>, strict: bool) -> crate::Error {
    let temp = locked_project();
    let root = temp.path();
    let mut arb = Arborist::new(root).with_script_options(
        Default::default(),
        Some(root.join("must-not-run")),
        false,
    );
    if let Some(value) = decision {
        arb = arb.with_script_policy(json!({"dep":value}));
    }
    let options = ReifyOptions {
        strict_allow_scripts: strict,
        ..Default::default()
    };
    let mut extracted = false;
    let result = arb.reify_with_options(options, |_, dest| {
        extracted = true;
        fs::create_dir_all(dest).unwrap();
        fs::write(dest.join("binding.gyp"), "{}").unwrap();
        fs::write(dest.join("package.json"), "{").unwrap();
        Ok(())
    });
    assert!(extracted);
    assert!(!root.join("node_modules/dep").exists());
    result.unwrap_err()
}

// npm/cli rebuild.js:1039, unreviewed. The error must precede execution.
#[test]
fn unreviewed_native_with_invalid_extracted_manifest() {
    let error = malformed_native(None, true);
    assert_eq!(error.code, "ESTRICTALLOWSCRIPTS");
    let command = "dep@1.0.0 (install: node-gyp rebuild)";
    assert!(error.message.contains(command), "{error}");
}

// npm/cli rebuild.js:1039, approved. The upstream run-script mock records
// only events. Run the strict build queue against the freshly extracted files,
// then verify that the real transaction still rejects the damaged manifest.
#[test]
fn approved_unreadable_native_queues_install_without_execution() {
    let temp = locked_project();
    let root = temp.path();
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    let arb = Arborist::new(root)
        .with_script_policy(json!({"dep":true}))
        .with_script_options(Default::default(), Some(root.join("must-not-run")), false);
    let options = ReifyOptions {
        strict_allow_scripts: true,
        ..Default::default()
    };
    let tree = arb.frozen_tree_with_options(options).unwrap();
    let mut events = None;
    let error = arb
        .reify_with_options(options, |node, dest| {
            assert_eq!(node.location, "node_modules/dep");
            fs::write(dest.join("binding.gyp"), "{}").unwrap();
            fs::write(dest.join("package.json"), "{").unwrap();
            let review = tree.review_native_install(&arb, node, dest).unwrap();
            assert!(events.replace(review).is_none());
            Ok(())
        })
        .unwrap_err();
    assert_eq!(events.unwrap(), ["install"]);
    assert_eq!(error.code, "EJSONPARSE");
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    assert!(!root.join("node_modules/dep").exists());
    assert!(!root.join("node_modules/.package-lock.json").exists());
}

#[test]
fn review_policy_alone_cannot_queue_an_unreadable_native_install() {
    for allowed in [None, Some(false)] {
        let temp = locked_project();
        let root = temp.path();
        let mut arb = Arborist::new(root).with_strict_script_review_policy(json!({"dep":true}));
        if let Some(allowed) = allowed {
            arb = arb.with_script_policy(json!({"dep":allowed}));
        }
        let options = ReifyOptions {
            strict_allow_scripts: true,
            ..Default::default()
        };
        let tree = arb.frozen_tree_with_options(options).unwrap();
        let mut called = false;
        let error = arb
            .reify_with_options(options, |node, dest| {
                fs::write(dest.join("binding.gyp"), "{}").unwrap();
                fs::write(dest.join("package.json"), "{").unwrap();
                assert!(tree
                    .review_native_install(&arb, node, dest)
                    .unwrap()
                    .is_empty());
                called = true;
                Ok(())
            })
            .unwrap_err();
        assert!(called);
        assert_eq!(error.code, "EJSONPARSE");
        assert!(!root.join("node_modules/dep").exists());
    }
}

// A fresh malformed extraction has no validated package identity to reuse.
// Neither an allow nor a deny decision can make it safe to publish.
#[test]
fn invalid_extracted_manifest_rolls_back_before_native_build() {
    for decision in [None, Some(false), Some(true)] {
        assert_eq!(malformed_native(decision, false).code, "EJSONPARSE");
        if decision.is_some() {
            assert_eq!(malformed_native(decision, true).code, "EJSONPARSE");
        }
    }
}

#[test]
fn approved_native_after_extraction_validation() {
    use crate::signal_handling::ReifyStep;
    use std::sync::{Arc, OnceLock};

    let temp = locked_project();
    let root = temp.path();
    let staged = Arc::new(OnceLock::<std::path::PathBuf>::new());
    let stage = staged.clone();
    let arb = Arborist::new(root)
        .with_script_policy(json!({"dep":true}))
        .with_reify_checkpoint(move |step| {
            if step == ReifyStep::Extract {
                let dep = stage.get().unwrap();
                // Damage the manifest after the package identity was checked.
                fs::write(dep.join("package.json"), "{").unwrap();
                native::native_stub(dep);
            }
            None
        });
    let options = ReifyOptions {
        strict_allow_scripts: true,
        ..Default::default()
    };
    arb.reify_with_options(options, |_, dest| {
        staged.set(dest.to_owned()).unwrap();
        fs::create_dir_all(dest).unwrap();
        let pkg = json!({"name":"dep","version":"1.0.0"});
        fs::write(dest.join("package.json"), pkg.to_string()).unwrap();
        fs::write(dest.join("binding.gyp"), "{}").unwrap();
        Ok(())
    })
    .unwrap();
    let dep = root.join("node_modules/dep");
    let raw = fs::read(dep.join("probe.json")).unwrap();
    let probe: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(probe["event"], "install");
    assert_eq!(probe["script"], "node-gyp rebuild");
    assert_eq!(probe["args"], json!(["rebuild"]));
    assert_eq!(fs::read_to_string(dep.join("package.json")).unwrap(), "{");
}

// npm/cli 7acc3775 test/arborist/rebuild.js "do nothing if
// ignoreScripts=true and binLinks=false". Observe loadActual directly.
#[test]
fn disabled_rebuild_skips_loading_default_nodes() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    for ignore_scripts in [true, false] {
        for no_bin_links in [true, false] {
            let options = ReifyOptions {
                ignore_scripts,
                no_bin_links,
                ..Default::default()
            };
            let result = arb.rebuild_from_actual(
                options,
                Selection::default(),
                |_, _| true,
                |_| Err(crate::Error::new("ETESTLOAD", "loadActual")),
            );
            if ignore_scripts && no_bin_links {
                let report = result.unwrap();
                assert!(report.scripts_run.is_empty());
                assert!(report.linked.is_empty());
            } else {
                assert_eq!(result.unwrap_err().code, "ETESTLOAD");
            }
        }
    }
}
