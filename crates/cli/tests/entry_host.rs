//! npm/cli test/lib/cli.js and test/lib/cli/entry.js (Artistic-2.0).
//! Metadata is scoped to this host. Native dispatch runs offline.
use modpkg_cli::{
    entry::{SessionExit, cli},
    npm::{Npm, Runtime},
};
use modpkg_config::ConfigLoader;
use std::{collections::BTreeMap, io, path::Path, process::Command};

#[derive(Default)]
struct Host {
    title: String,
    verbose: Vec<String>,
    info: Vec<String>,
}

impl Runtime for Host {
    fn set_title(&mut self, title: &str) {
        self.title = title.into();
    }

    fn info(&mut self, message: &str) {
        self.info.push(message.into());
    }

    fn verbose(&mut self, key: &str, value: &str) {
        self.verbose.push(format!("{key} {value}"));
    }

    fn public(&self) -> &[&str] {
        &["root", "install", "or", "whatever"]
    }
}

fn session(root: &Path) -> Npm {
    let mut config = ConfigLoader::from_process().unwrap();
    config.cwd = root.to_owned();
    config.env = BTreeMap::from([
        ("HOME".into(), root.display().to_string()),
        ("PREFIX".into(), root.display().to_string()),
    ]);
    Npm::new(config)
}

#[test]
fn returns_entry_value() {
    let dir = tempfile::tempdir().unwrap();
    let mut npm = session(dir.path());
    let result = cli(
        &mut npm,
        &BTreeMap::new(),
        &[],
        &mut Host::default(),
        "v24.15.0",
        |loaded, _| {
            assert!(loaded.loaded());
            "ENTRY"
        },
    );
    assert_eq!(result.unwrap(), "ENTRY");
}

fn run(root: &Path, args: &[&str]) -> (Host, String) {
    let mut npm = session(root);
    let mut host = Host::default();
    let versions = Command::new("node")
        .env_remove("NODE_OPTIONS")
        .arg("--version")
        .output()
        .unwrap();
    assert!(versions.status.success());
    let raw = String::from_utf8(versions.stdout).unwrap();
    let node = raw.trim();
    let argv = args.iter().map(|v| v.to_string()).collect::<Vec<_>>();
    let output = cli(
        &mut npm,
        &BTreeMap::new(),
        &argv,
        &mut host,
        node,
        |_, invocation| {
            Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .env("npm_config_offline", "true")
                .args(invocation)
                .output()
                .unwrap()
        },
    )
    .unwrap();
    assert_eq!(argv.as_slice(), args);
    assert_eq!(
        host.info,
        [
            format!("using npm@{}", npm.version),
            format!("using node@{node}")
        ]
    );
    assert_eq!(host.title, npm.title());
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let mut stderr = Vec::new();
    let exit = SessionExit::new(Some(npm), io::sink(), &mut stderr).unwrap();
    let result = output
        .status
        .success()
        .then_some(())
        .ok_or_else(|| modpkg_cli::entry::CommandFailure::new("native startup failed"));
    assert_eq!(exit.finish(result).unwrap(), 0);
    assert!(stderr.is_empty());
    (host, String::from_utf8(output.stdout).unwrap())
}

#[test]
fn root_startup() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let modules = root.join("node_modules");
    std::fs::create_dir(&modules).unwrap();
    let (host, output) = run(root, &["root"]);
    assert_eq!(host.title, "npm root");
    assert_eq!(
        host.verbose,
        ["cli node npm", "title npm root", r#"argv "root""#]
    );
    assert_eq!(output.lines().count(), 1);
    assert_eq!(
        Path::new(output.trim()).canonicalize().unwrap(),
        modules.canonicalize().unwrap()
    );
}

#[test]
fn versions_startup() {
    let temp = tempfile::tempdir().unwrap();
    let (host, output) = run(
        temp.path(),
        &["install", "or", "whatever", "--versions", "--json"],
    );
    assert_eq!(host.title, "npm install or whatever");
    assert_eq!(
        host.verbose,
        [
            "cli node npm",
            "title npm install or whatever",
            r#"argv "install" "or" "whatever" "--versions" "--json""#
        ]
    );
    let data: serde_json::Value = serde_json::from_str(&output).unwrap();
    for key in ["npm", "node", "v8"] {
        assert!(data[key].is_string(), "{key}");
    }
    assert!(!temp.path().join("node_modules").exists());
    assert!(!temp.path().join("package-lock.json").exists());
}
