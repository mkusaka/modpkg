//! npm/arborist #325. The explicit provider wins over a sibling's conflicting
//! peer unless strict peer resolution is requested.
#[path = "support/isolated_registry.rs"]
mod isolated_registry;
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

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/build-ideal-tree.js
// passes strictPeerDeps to PlaceDep even in the shallow global tree.
#[test]
fn global_preview_reports_a_transitive_peer_conflict_before_publication() {
    let graph = conflicting_peer_graph();
    let server = isolated_registry::Registry::start(&graph, false);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    fs::create_dir_all(prefix.join("lib")).unwrap();
    let cases: &[(&[&str], bool, bool)] = &[
        (&[], true, true),
        (&["--strict-peer-deps"], false, false),
        (&["--strict-peer-deps", "--force"], true, true),
        (&["--strict-peer-deps", "--legacy-peer-deps"], true, false),
        (&["--loglevel=error"], true, false),
    ];
    for &(flags, success, warn) in cases {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("NO_PROXY", "*")
            .args(["install", "--global", "--dry-run", "--ignore-scripts"])
            .args(["--no-audit", "--no-fund", "--prefix"])
            .arg(&prefix)
            .args(["--fetch-retries=0", "--registry", &server.url, "--cache"])
            .arg(root.join("cache"))
            .args(flags)
            .arg("a")
            .output()
            .unwrap();
        assert_eq!(out.status.success(), success, "{flags:?}: {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        let warning = "ERESOLVE overriding peer dependency";
        assert_eq!(err.matches(warning).count(), usize::from(warn), "{err}");
        if !success {
            assert!(err.contains("ERESOLVE"), "{err}");
        }
        assert!(!prefix.join("node_modules").exists());
        assert!(!prefix.join("lib/node_modules").exists());
        assert!(!root.join("package-lock.json").exists());
    }

    // Link.linkInstall forwards flatOptions into the same global phase.
    // A successful preview leaves no global manifest for its local phase.
    let manifest = r#"{"name":"app"}"#;
    fs::write(root.join("package.json"), manifest).unwrap();
    for (flag, code) in [
        ("--strict-peer-deps", "ERESOLVE"),
        ("--legacy-peer-deps", "ENOENT"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("NO_PROXY", "*")
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &prefix)
            .args(["link", "--dry-run", "--ignore-scripts", flag, "true"])
            .args(["--fetch-retries=0", "--registry", &server.url, "--cache"])
            .arg(root.join("cache"))
            .arg("a")
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(code), "{flag}: {err}");
        assert!(!err.contains("overriding peer dependency"));
        assert!(!root.join("node_modules").exists());
        assert!(!prefix.join("node_modules").exists());
        assert!(!prefix.join("lib/node_modules").exists());
        let saved = fs::read_to_string(root.join("package.json")).unwrap();
        assert_eq!(saved, manifest);
    }
}

fn conflicting_peer_graph() -> serde_json::Value {
    json!({"registry":[
        {"name":"a","version":"1.0.0","dependencies":{"x":"1","j":"1"}},
        {"name":"x","version":"1.0.0","peerDependencies":{"j":"2"}},
        {"name":"j","version":"1.0.0"},
        {"name":"j","version":"2.0.0"}
    ]})
}

// npm/cli 7acc3775 workspaces/libnpmexec/lib/index.js passes flatOptions
// to the cache Arborist. Conflicts must fail before starting --call.
#[test]
fn exec_checks_peer_settings_before_running_the_command() {
    let server = isolated_registry::Registry::start(&conflicting_peer_graph(), false);
    let cases: &[(&[&str], bool)] = &[
        (&[], false),
        (&["--no-strict-peer-deps"], true),
        (&["--legacy-peer-deps"], true),
        (&["--force"], true),
    ];
    for &(flags, ok) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("NO_PROXY", "*")
            .args(["exec", "--yes", "--ignore-scripts", "--strict-peer-deps"])
            .args(["--fetch-retries=0", "--registry", &server.url, "--cache"])
            .arg(root.join("cache"))
            .args(flags)
            .args(["--package=a", "--call", "echo invoked > marker"])
            .output()
            .unwrap();
        assert_eq!(out.status.success(), ok, "{flags:?}: {out:?}");
        assert_eq!(root.join("marker").is_file(), ok);
        if ok {
            // The explicit provider is private to a when its peer requires
            // another version. Legacy mode ignores that peer entirely.
            let legacy = flags.contains(&"--legacy-peer-deps");
            let modules = root.join("cache/_npx/1f40fc92da241694/node_modules");
            let data = fs::read(modules.join("j/package.json")).unwrap();
            let pkg: serde_json::Value = serde_json::from_slice(&data).unwrap();
            assert_eq!(pkg["version"], if legacy { "1.0.0" } else { "2.0.0" });
            let private = modules.join("a/node_modules/j/package.json");
            assert_eq!(private.is_file(), !legacy);
            if !legacy {
                let data = fs::read(private).unwrap();
                let pkg: serde_json::Value = serde_json::from_slice(&data).unwrap();
                assert_eq!(pkg["version"], "1.0.0");
            }
        } else {
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains("ERESOLVE"), "{err}");
        }
        assert!(!root.join("node_modules").exists());
        assert!(!root.join("package-lock.json").exists());
    }
}

// npm/cli 7acc3775 init.js execCreate forwards flatOptions to libnpmexec
// after translating the initializer to its create-* registry request.
#[test]
fn initializer_rejects_a_strict_peer_conflict_before_running_the_creator() {
    let mut graph = conflicting_peer_graph();
    graph["registry"][0]["name"] = "create-demo".into();
    graph["registry"][0]["bin"] = json!({"create-demo":"bin.js"});
    let server = isolated_registry::Registry::start(&graph, false);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = r#"{"name":"app"}"#;
    fs::write(root.join("package.json"), manifest).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("NO_PROXY", "*")
        .args(["init", "--yes", "--ignore-scripts", "--strict-peer-deps"])
        .args(["--registry", &server.url, "--cache"])
        .arg(root.join("cache"))
        .arg("demo")
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("ERESOLVE"), "{err}");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("bin"));
    let saved = fs::read_to_string(root.join("package.json")).unwrap();
    assert_eq!(saved, manifest);
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package-lock.json").exists());
}

// npm/cli 7acc3775 workspaces/arborist/test/arborist/build-ideal-tree.js
// "dedupe example - deduped because preferDedupe=true". A compatible
// downgrade removes the narrower consumer's nested copy in both layouts.
#[test]
fn global_and_exec_forward_prefer_dedupe_to_the_isolated_tree() {
    let graph = dedupe_graph();
    let server = isolated_registry::Registry::start(&graph, false);
    for global in [true, false] {
        for prefer in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
            let prefix = root.join("global");
            fs::create_dir_all(prefix.join("lib")).unwrap();
            let cache = root.join("cache");
            let mut cli = Command::new(env!("CARGO_BIN_EXE_mod"));
            cli.current_dir(root)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .env("NO_PROXY", "*")
                .arg(if global { "install" } else { "exec" })
                .args(["--ignore-scripts", "--fetch-retries=0", "--registry"])
                .arg(&server.url)
                .arg("--cache")
                .arg(&cache)
                .arg(format!("--prefer-dedupe={prefer}"));
            let modules = if global {
                cli.args(["--global", "--prefix"]).arg(&prefix).arg("a");
                let base = if cfg!(windows) {
                    prefix
                } else {
                    prefix.join("lib")
                };
                base.join("node_modules/a/node_modules")
            } else {
                cli.args(["--yes", "--package=a", "--call", "echo invoked"]);
                cache.join("_npx/1f40fc92da241694/node_modules")
            };
            let out = cli.output().unwrap();
            assert!(out.status.success(), "{global} {prefer}: {out:?}");
            let data = fs::read(modules.join("j/package.json")).unwrap();
            let pkg: serde_json::Value = serde_json::from_slice(&data).unwrap();
            assert_eq!(pkg["version"], if prefer { "1.0.0" } else { "2.0.0" });
            let nested = modules.join("x/node_modules/j/package.json");
            assert_eq!(nested.is_file(), !prefer);
            assert!(!root.join("node_modules").exists());
            assert!(!root.join("package-lock.json").exists());
        }
    }
}

fn dedupe_graph() -> serde_json::Value {
    json!({"registry":[
        {"name":"a","version":"1.0.0","dependencies":{"x":"1","j":"1||2"}},
        {"name":"x","version":"1.0.0","dependencies":{"j":"1"}},
        {"name":"j","version":"2.0.0"},
        {"name":"j","version":"1.0.0"}
    ]})
}

// npm/cli 7acc3775 workspaces/arborist/test/arborist/build-ideal-tree.js
// "dedupe example - nested because legacyBundling=true". libnpmexec
// preserves installStrategy when it creates a cache Arborist.
#[test]
fn exec_respects_the_requested_cache_layout() {
    let server = isolated_registry::Registry::start(&dedupe_graph(), false);
    for strategy in ["nested", "shallow", "linked"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("NO_PROXY", "*")
            .args(["exec", "--yes", "--ignore-scripts", "--prefer-dedupe"])
            .args(["--fetch-retries=0", "--registry", &server.url, "--cache"])
            .arg(root.join("cache"))
            .args(["--install-strategy", strategy, "--package=a"])
            .args(["--call", "echo invoked > marker"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{strategy}: {out:?}");
        assert!(root.join("marker").is_file());
        let modules = root.join("cache/_npx/1f40fc92da241694/node_modules");
        assert!(modules.join("a/package.json").is_file());
        assert!(!modules.join("x").exists());
        if strategy == "linked" {
            assert!(modules.join(".store").is_dir());
            let target = modules.join("a").canonicalize().unwrap();
            let store = modules.join(".store").canonicalize().unwrap();
            assert!(target.starts_with(store));
            assert!(target.parent().unwrap().join("x/package.json").is_file());
        } else {
            let deps = modules.join("a/node_modules");
            assert!(deps.join("x/package.json").is_file());
            let nested = deps.join("x/node_modules/j/package.json");
            assert_eq!(nested.is_file(), strategy == "nested");
        }
        assert!(!root.join("node_modules").exists());
    }
}
