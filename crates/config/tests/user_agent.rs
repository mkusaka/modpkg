//! npm/cli workspaces/config/test/definitions/definitions.js.
use modpkg_config::{Config, Runtime};
use std::collections::BTreeMap;

fn runtime() -> Runtime<'static> {
    Runtime {
        node_version: "v14.8.0",
        npm_version: "1.2.3",
        platform: "linux",
        arch: "x64",
        ci_name: None,
    }
}

fn config(args: &[(&str, &str)]) -> Config {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let env = BTreeMap::from([
        ("HOME".into(), root.display().to_string()),
        ("PREFIX".into(), root.display().to_string()),
    ]);
    let cli = args
        .iter()
        .map(|&(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    Config::load_from(root, &env, &cli, None).unwrap()
}

#[test]
fn template() {
    for (input, expected) in [
        (vec![], false),
        (vec![("workspaces", "true")], true),
        (vec![("workspace", "foo")], true),
    ] {
        let cfg = config(&input);
        let original = cfg.flat_at(0)["userAgent"].clone();
        assert!(original.as_str().unwrap().contains("{workspaces}"));
        for ci_name in [None, Some("foo")] {
            let mut env = BTreeMap::new();
            let runtime = Runtime {
                ci_name,
                ..runtime()
            };
            let flat = cfg.flat_with_runtime(0, runtime, &mut env);
            let suffix = ci_name.map(|ci| format!(" ci/{ci}")).unwrap_or_default();
            let target = format!("npm/1.2.3 node/v14.8.0 linux x64 workspaces/{expected}{suffix}");
            assert_eq!(flat["userAgent"], target);
            assert_eq!(env["npm_config_user_agent"], target);
            assert_eq!(cfg.flat_at(0)["userAgent"], original);
        }
    }
}
#[test]
fn ci_variants() {
    let cfg = config(&[]);
    for (ci, server, runner, expected) in [
        (
            "GitHub Actions",
            "https://github.com",
            "github-hosted",
            "github-actions/dotcom-hosted",
        ),
        (
            "GitHub Actions",
            "https://github.com",
            "self-hosted",
            "github-actions/dotcom-selfhosted",
        ),
        (
            "GitHub Actions",
            " https://GitHub.com ",
            " self-hosted ",
            "github-actions/dotcom-selfhosted",
        ),
        (
            "GitHub Actions",
            "https://github.com",
            "<absent>",
            "github-actions/dotcom",
        ),
        (
            "GitHub Actions",
            "https://github.com",
            "",
            "github-actions/dotcom",
        ),
        (
            "GitHub Actions",
            "https://github.com",
            "   ",
            "github-actions/dotcom",
        ),
        (
            "GitHub Actions",
            "https://octocorp.ghe.com",
            "github-hosted",
            "github-actions/ghecom",
        ),
        (
            "GitHub Actions",
            "https://ghe.com",
            "github-hosted",
            "github-actions/ghecom",
        ),
        (
            "GitHub Actions",
            "https://evil.example/x.ghe.com",
            "self-hosted",
            "github-actions/ghes",
        ),
        (
            "GitHub Actions",
            "https://github.example.com",
            "self-hosted",
            "github-actions/ghes",
        ),
        ("GitHub Actions", "", "", "github-actions"),
        ("GitHub Actions", "<absent>", "<absent>", "github-actions"),
        ("GitHub Actions", "   ", "github-hosted", "github-actions"),
        (
            "Travis CI",
            "https://github.com",
            "github-hosted",
            "travis-ci",
        ),
    ] {
        let mut env = BTreeMap::new();
        if server != "<absent>" {
            env.insert("GITHUB_SERVER_URL".into(), server.into());
        }
        if runner != "<absent>" {
            env.insert("RUNNER_ENVIRONMENT".into(), runner.into());
        }
        let flat = cfg.flat_with_runtime(
            0,
            Runtime {
                ci_name: Some(ci),
                ..runtime()
            },
            &mut env,
        );
        let target = format!("npm/1.2.3 node/v14.8.0 linux x64 workspaces/false ci/{expected}");
        assert_eq!(flat["userAgent"], target);
        assert_eq!(env["npm_config_user_agent"], target);
    }
}
#[test]
fn template_preserves_custom_text() {
    let cfg = config(&[("user-agent", "mod/{NPM-Version} {custom} {CoDe} {ARCH}")]);
    let mut env = BTreeMap::new();
    assert_eq!(
        cfg.flat_with_runtime(0, runtime(), &mut env)["userAgent"],
        "mod/1.2.3 {custom} {CoDe} x64"
    );
}

#[test]
fn expanded_variables_are_not_exported() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let env = BTreeMap::from([
        ("HOME".into(), root.display().to_string()),
        ("PREFIX".into(), root.display().to_string()),
        ("TEST_PRIVATE".into(), "private-fixture".into()),
    ]);
    let cli = BTreeMap::from([("user-agent".into(), "example/${TEST_PRIVATE}".into())]);
    let cfg = Config::load_from(root, &env, &cli, None).unwrap();
    let mut child = BTreeMap::new();
    let flat = cfg.flat_with_runtime(0, runtime(), &mut child);
    assert!(!flat.contains_key("userAgent"));
    assert!(!child.contains_key("npm_config_user_agent"));
}
