//! npm/arborist #325. The explicit provider wins over a sibling's conflicting
//! peer unless strict peer resolution is requested.
use serde_json::json;
use std::{fs, process::Command};

#[test]
fn locked_transitive_peer_conflict_warns_or_fails_before_reification() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"fixture","dependencies":{"a":"3"}});
    let lock = json!({"name":"fixture","lockfileVersion":3,"requires":true,"packages":{
        "":pkg,
        "node_modules/a":{"version":"3.0.0","dependencies":{"x":"","y":"","j":"3"}},
        "node_modules/x":{"version":"1.0.0","peerDependencies":{"j":"1"}},
        "node_modules/j":{"version":"1.0.0","peer":true},
        "node_modules/a/node_modules/y":{"version":"1.0.0","peerDependencies":{"j":"2"}},
        "node_modules/a/node_modules/j":{"version":"3.0.0"}
    }});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    for command in ["install", "ci"] {
        // npm/cli 7acc3775 workspaces/arborist/lib/place-dep.js
        // warnPeerConflict emits log.warn, independent of strict resolution.
        for (strict, force, level) in [
            (false, false, "warn"),
            (true, false, "warn"),
            (true, true, "warn"),
            (false, false, "error"),
            (true, true, "silent"),
            (true, false, "error"),
        ] {
            let output = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .args([
                    command,
                    "--offline",
                    "--ignore-scripts",
                    "--dry-run",
                    "--no-audit",
                ])
                .arg(format!("--strict-peer-deps={strict}"))
                .arg(format!("--force={force}"))
                .arg(format!("--loglevel={level}"))
                .output()
                .unwrap();
            let text = String::from_utf8(output.stderr).unwrap();
            assert_eq!(
                output.status.success(),
                !strict || force,
                "{command} {text}"
            );
            if strict && !force {
                assert!(text.contains("ERESOLVE"), "{text}");
                assert!(!text.contains("overriding peer dependency"));
            } else if level != "warn" {
                assert!(!text.contains("overriding peer dependency"), "{text}");
                assert!(!text.contains("j@2 from node_modules/a/node_modules/y"));
            } else {
                assert_eq!(
                    text.matches("ERESOLVE overriding peer dependency").count(),
                    1,
                    "{command} {text}"
                );
                assert!(
                    text.contains("j@2 from node_modules/a/node_modules/y"),
                    "{text}"
                );
            }
            assert!(!root.join("node_modules").exists());
            assert_eq!(
                fs::read_to_string(root.join("package-lock.json")).unwrap(),
                lock.to_string()
            );
        }
    }
}
