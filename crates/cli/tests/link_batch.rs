//! npm link resolves the global request set before publishing any package.
#[path = "support/isolated_registry.rs"]
mod isolated_registry;
use isolated_registry::Registry;
use serde_json::json;
use std::{fs, path::Path, process::Command};

fn exercise(oracle: Option<&Path>, missing: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = root.join("project");
    let prefix = root.join("prefix");
    let global = prefix.join(if cfg!(windows) {
        "node_modules"
    } else {
        "lib/node_modules"
    });
    let local = project.join("node_modules");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&global).unwrap();
    let package = r#"{"name":"app","version":"1.0.0","private":true}"#;
    fs::write(project.join("package.json"), package).unwrap();
    let registry = Registry::start(
        &json!({"registry":[
            {"name":"one","version":"1.0.0","bin":{"first":"bin.js"}},
            {"name":"two","version":"1.0.0"}
        ]}),
        false,
    );
    let mut command = if let Some(cli) = oracle {
        let mut c = Command::new("node");
        c.arg(cli);
        c
    } else {
        Command::new(env!("CARGO_BIN_EXE_mod"))
    };
    for (k, _) in std::env::vars_os() {
        let name = k.to_string_lossy().to_ascii_lowercase();
        if name.starts_with("npm_") || name.ends_with("_proxy") {
            command.env_remove(k);
        }
    }
    let output = command
        .current_dir(&project)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_prefix", &prefix)
        .env("npm_config_update_notifier", "false")
        .args([
            "link",
            "one",
            if missing { "not-found" } else { "two" },
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
            "--fetch-retries=0",
            "--registry",
            &registry.url,
            "--cache",
        ])
        .arg(root.join("cache"))
        .output()
        .unwrap();
    assert_eq!(output.status.success(), !missing, "{output:?}");
    for name in ["one", "two"] {
        assert_eq!(global.join(name).is_dir(), !missing, "{name} {output:?}");
        assert_eq!(local.join(name).is_symlink(), !missing, "{name} {output:?}");
        if !missing {
            assert_eq!(
                local.join(name).canonicalize().unwrap(),
                global.join(name).canonicalize().unwrap()
            );
        }
    }
    #[cfg(unix)]
    for file in [prefix.join("bin/first"), local.join(".bin/first")] {
        assert_eq!(file.is_symlink(), !missing, "{file:?}");
        if !missing {
            assert_eq!(
                file.canonicalize().unwrap(),
                global.join("one/bin.js").canonicalize().unwrap()
            );
        }
    }
    assert_eq!(
        fs::read_to_string(project.join("package.json")).unwrap(),
        package
    );
}

#[test]
fn two_global_requests_publish_together() {
    for missing in [true, false] {
        exercise(None, missing);
        if let Some(path) = std::env::var_os("MODPKG_NPM_ORACLE") {
            exercise(Some(Path::new(&path)), missing);
        }
    }
}
