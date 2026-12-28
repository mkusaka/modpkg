//! Compare npm/cli outdated.js #getOutdatedInfo with the flattened omit list.
#[path = "support/registry.rs"]
mod registry;
use serde_json::{Value, json};
use std::{fs, net::TcpListener, path::Path, process::Command};

fn check(args: &[&str], production: bool, npmrc: &str, included: bool) {
    compare(args, production, npmrc, included, false)
}

fn compare(args: &[&str], production: bool, npmrc: &str, included: bool, missing_prod: bool) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("app");
    let dev = root.join("node_modules/tool");
    if missing_prod {
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"name":"app","version":"1.0.0","dependencies":{"tool":"^1.0.0"}}"#,
        )
        .unwrap();
    } else {
        fs::create_dir_all(&dev).unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"name":"app","version":"1.0.0","devDependencies":{"tool":"^1.0.0"}}"#,
        )
        .unwrap();
        fs::write(
            dev.join("package.json"),
            r#"{"name":"tool","version":"1.0.0"}"#,
        )
        .unwrap();
    }
    fs::write(root.join(".npmrc"), npmrc).unwrap();

    let run = |mut command: Command| {
        let home = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let registry = format!("http://{}/", listener.local_addr().unwrap());
        let worker = included.then(|| {
            let doc = json!({"name":"tool","dist-tags":{"latest":"1.1.0"},
                "versions":{"1.1.0":{"name":"tool","version":"1.1.0"}}});
            registry::serve(listener.try_clone().unwrap(), vec![("200 OK", doc)])
        });
        command.current_dir(&root).env_clear();
        for key in [
            "PATH",
            "SystemRoot",
            "COMSPEC",
            "PATHEXT",
            "TEMP",
            "TMP",
            "TMPDIR",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        if production {
            command.env("NODE_ENV", "production");
        }
        let result = command
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("npm_config_userconfig", home.path().join("user.npmrc"))
            .env("npm_config_globalconfig", home.path().join("global.npmrc"))
            .env("npm_config_update_notifier", "false")
            .env("npm_config_registry", registry)
            .env("npm_config_fetch_timeout", "3000")
            .env("npm_config_fetch_retries", "0")
            .args(["outdated", "--json"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            result.status.code(),
            Some(i32::from(included)),
            "{args:?} {result:?}"
        );
        let data: Value = serde_json::from_slice(&result.stdout).unwrap();
        if let Some(worker) = worker {
            assert_eq!(worker.join().unwrap()[0].0, "GET /tool");
            assert_eq!(data["tool"]["wanted"], "1.1.0");
            if missing_prod {
                assert!(data["tool"].get("current").is_none());
                assert!(data["tool"].get("location").is_none());
            } else {
                assert_eq!(data["tool"]["current"], "1.0.0");
                assert!(Path::new(data["tool"]["location"].as_str().unwrap()).is_dir());
            }
        } else {
            assert_eq!(data, json!({}));
        }
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        result.stdout
    };

    let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, run(npm), "{args:?}");
    }
}

#[test]
fn include_beats_omit_regardless_of_order() {
    check(&["--omit=dev", "--include", "dev"], false, "", true);
    check(
        &["--include=dev", "--omit=peer", "--omit=dev"],
        false,
        "",
        true,
    );
    check(&["--include=dev"], false, "omit[]=dev\n", true);
}

#[test]
fn production_defaults_and_explicit_includes_filter_before_fetching() {
    check(&[], true, "", false);
    check(&["--include=dev"], true, "", true);
    check(&["--only=prod"], false, "", false);
    check(&["--no-production"], false, "omit[]=dev\n", true);
}

#[test]
fn missing_production_dependencies_distinguish_cli_and_inherited_omit() {
    compare(&["--omit=prod"], false, "", true, true);
    compare(&[], false, "omit[]=prod\n", false, true);
    compare(&["--omit=prod"], false, "omit[]=prod\n", true, true);
}
