//! npm/cli test/lib/npm.js and test/lib/cli/entry.js (ISC). Use a scoped
//! host for process.title and verbose output. No process globals are changed.
use modpkg_cli::npm::{Npm, Runtime};
use modpkg_config::ConfigLoader;
use std::collections::BTreeMap;

#[derive(Default, Debug)]
struct Host {
    title: String,
    records: Vec<String>,
}

impl Runtime for Host {
    fn set_title(&mut self, title: &str) {
        self.title = title.into();
    }

    fn verbose(&mut self, key: &str, value: &str) {
        self.records.push(format!("{key} {value}"));
    }

    fn public(&self) -> &[&str] {
        &[
            "ls",
            "version",
            "token",
            "revoke",
            "notatoken",
            "u",
            "https://npmjs.org/",
            "https://npmjs.org/password",
        ]
    }
}

fn capture(args: &[&str]) -> Host {
    let dir = tempfile::tempdir().unwrap();
    let mut config = ConfigLoader::from_process().unwrap();
    config.cwd = dir.path().to_owned();
    config.env = BTreeMap::from([
        ("HOME".into(), dir.path().display().to_string()),
        ("PREFIX".into(), dir.path().display().to_string()),
    ]);
    let mut npm = Npm::new(config);
    let mut host = Host::default();
    let cli = BTreeMap::from([
        ("usage".into(), "true".into()),
        ("scope".into(), "foo".into()),
    ]);
    let invocation = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    npm.load_with_runtime(&cli, &invocation, &mut host, |_, _| {})
        .unwrap();
    assert_eq!(npm.title(), host.title);
    assert_eq!(invocation.as_slice(), args);
    host
}

#[test]
fn basic_title() {
    assert_eq!(capture(&["ls"]).title, "npm ls");
}

#[test]
fn revoke_token() {
    let token = format!("npm_{}", "a".repeat(36));
    let host = capture(&["token", "revoke", &token]);
    assert_eq!(host.title, "npm token revoke npm_***");
    assert!(!format!("{host:?}").contains(&token));
}

#[test]
fn revoke_label() {
    let host = capture(&["token", "revoke", "notatoken"]);
    assert_eq!(host.title, "npm token revoke notatoken");
}

#[test]
fn sanitized_argv() {
    let host = capture(&[
        "version",
        "--registry",
        "https://u:password@npmjs.org/password",
    ]);
    assert_eq!(host.title, "npm version");
    assert_eq!(
        host.records,
        [
            "cli node npm",
            "title npm version",
            r#"argv "version" "--registry" "https://u:***@npmjs.org/password""#
        ]
    );
    assert!(!format!("{host:?}").contains("password@"));
}

#[test]
fn sanitized_equals() {
    let host = capture(&["version", "--registry=https://u:password@npmjs.org"]);
    assert_eq!(
        host.records[2],
        r#"argv "version" "--registry" "https://u:***@npmjs.org""#
    );
    assert!(!format!("{host:?}").contains("password@"));
}

#[test]
fn never_report_unapproved_data() {
    for arg in [
        "--registry=https://private:private@npmjs.org/?q=private#private",
        "--registry=https://npmjs.org/private",
        "--registry=https://private.invalid/",
        "--registry=private",
        "--otp=private",
        "--password",
        "--",
        "private",
        "private\nls",
    ] {
        let host = capture(&["version", arg, "private"]);
        assert!(!format!("{host:?}").contains("private"));
    }
}
