//! Ports of workspaces/config/test/index.js workspace prefix discovery.
use modpkg_config::{Config, Source};
use std::{collections::BTreeMap, fs, path::Path};

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["./workspaces/*"]}"#,
    )
    .unwrap();
    fs::write(root.join(".npmrc"), "tag=from-root").unwrap();
    for name in ["one", "two", "three"] {
        let member = root.join("workspaces").join(name);
        fs::create_dir_all(member.join("src")).unwrap();
        fs::write(
            member.join("package.json"),
            format!(r#"{{"name":"{name}","version":"1.0.0"}}"#),
        )
        .unwrap();
    }
    fs::write(root.join("workspaces/three/.npmrc"), "tag=ignored").unwrap();
    dir
}
fn load(root: &Path, cwd: &Path, args: &[(&str, &str)], exclude: Option<&Path>) -> Config {
    let env = BTreeMap::from([
        ("HOME".into(), root.join("home").display().to_string()),
        ("PREFIX".into(), root.join("global").display().to_string()),
    ]);
    let cli = args
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect();
    Config::discover_from(cwd, &env, &cli, None, exclude).unwrap()
}
#[test]
fn implicit_workspace() {
    let dir = fixture();
    let root = dir.path();
    let member = root.join("workspaces").join("one");
    for cwd in [&member, &member.join("src")] {
        let cfg = load(root, cwd, &[], None);
        assert_eq!(cfg.prefix(), Some(root));
        assert_eq!(cfg.get_all("workspace"), [member.display().to_string()]);
        assert_eq!(cfg.source("workspace"), Some(Source::Default));
        assert_eq!(cfg.get("tag"), Some("from-root"));
        assert_eq!(cfg.discovery_messages().len(), 1);
        assert!(cfg.discovery_messages()[0].starts_with("found workspace root at"));
    }
}
#[test]
fn explicit_sibling() {
    let dir = fixture();
    let root = dir.path();
    let member = root.join("workspaces").join("one");
    let cfg = load(root, &member, &[("workspace", "../two")], None);
    assert_eq!(cfg.prefix(), Some(root));
    assert_eq!(cfg.get_all("workspace"), ["../two"]);
    assert_eq!(cfg.source("workspace"), Some(Source::Cli));
    assert_eq!(cfg.discovery_messages().len(), 1);
    assert!(cfg.discovery_messages()[0].starts_with("found workspace root at"));
}
#[test]
fn ignored_workspace_config() {
    let dir = fixture();
    let root = dir.path();
    let member = root.join("workspaces").join("three");
    let cfg = load(root, &member, &[], None);
    assert_eq!(cfg.prefix(), Some(root));
    assert_eq!(cfg.get("tag"), Some("from-root"));
    assert_eq!(cfg.get_all("workspace"), [member.display().to_string()]);
    let messages = cfg.discovery_messages();
    assert_eq!(messages.len(), 2);
    assert!(messages[0].starts_with("ignoring workspace config"));
    assert!(messages[1].starts_with("found workspace root at"));
}
#[test]
fn skip_auto_detection() {
    let dir = fixture();
    let root = dir.path();
    let member = root.join("workspaces").join("one");
    for (args, exclude) in [
        (vec![("prefix", "./")], None),
        (vec![("workspaces", "false")], None),
        (vec![("global", "true")], None),
        (vec![("location", "global")], None),
        (vec![], Some(member.as_path())),
    ] {
        let cfg = load(root, &member, &args, exclude);
        assert_eq!(
            cfg.path(Source::Project),
            Some(member.join(".npmrc").as_path())
        );
        assert!(cfg.get_all("workspace").is_empty());
        assert!(cfg.discovery_messages().is_empty());
    }
}
#[test]
fn invalid_intermediate_manifest() {
    let dir = fixture();
    let root = dir.path();
    let member = root.join("workspaces").join("one");
    fs::write(root.join("workspaces/package.json"), "not-json").unwrap();
    let cfg = load(root, &member, &[], None);
    assert_eq!(cfg.prefix(), Some(root));
    assert_eq!(cfg.get_all("workspace"), [member.display().to_string()]);
    assert_eq!(cfg.discovery_messages().len(), 1);
    assert!(cfg.discovery_messages()[0].starts_with("found workspace root at"));
}
#[test]
fn non_member_uses_own_project() {
    let dir = fixture();
    let root = dir.path();
    let other = root.join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("package.json"), "{}").unwrap();
    let cfg = load(root, &other, &[], None);
    assert_eq!(cfg.prefix(), Some(other.as_path()));
    assert_eq!(cfg.get("tag"), None);
    assert!(cfg.get_all("workspace").is_empty());
}
