//! npm/cli test/lib/docs.js:33. Compare a complete synthetic session only.
//! Flat options can contain credentials and are never a printable CLI report.
use modpkg_cli::npm::Npm;
use modpkg_config::{ConfigLoader, Runtime};
use serde_json::Value;
use std::{collections::BTreeMap, fs};

#[test]
fn flat_options() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let npm_root = root.join("other");
    fs::create_dir(&npm_root).unwrap();
    fs::write(npm_root.join("package.json"), r#"{"version":"1.1.1"}"#).unwrap();
    let pkg = modpkg_package_json::PackageJson::load(&npm_root).unwrap();
    let mut loader = ConfigLoader::from_process().unwrap();
    loader.cwd = root.into();
    loader.exec_path = root.join("node");
    loader.env = BTreeMap::from([
        ("HOME".into(), root.display().to_string()),
        ("USERPROFILE".into(), root.display().to_string()),
        ("PREFIX".into(), root.join("global").display().to_string()),
        ("EDITOR".into(), "{EDITOR}".into()),
        ("SHELL".into(), "{SHELL}".into()),
        ("ComSpec".into(), "{SHELL}".into()),
        ("CI".into(), "true".into()),
        ("NO_COLOR".into(), "1".into()),
    ]);
    let mut session = Npm::new(loader);
    session.version = "3.3.3";
    let gyp = root.join("node_modules/node-gyp/bin/node-gyp.js");
    let flags = BTreeMap::from([
        ("cache".into(), root.join("cache").display().to_string()),
        ("node-gyp".into(), gyp.display().to_string()),
        ("fetch-retries".into(), "0".into()),
    ]);
    session.load(&flags, |_, _| {}).unwrap();
    session.exec("version", None, |_, _| ()).unwrap();
    let runtime = Runtime {
        node_version: "2.2.2",
        npm_version: pkg.content["version"].as_str().unwrap(),
        platform: "{PLATFORM}",
        arch: "{ARCH}",
        ci_name: Some("{CI}"),
    };
    let mut flat = session
        .flat_options_with_runtime(0, runtime, &npm_root)
        .unwrap();
    let cwd = root.display().to_string().replace('\\', "/");
    for v in flat.values_mut() {
        if let Value::String(s) = v {
            *s = s.replace('\\', "/").replace(&cwd, "{CWD}");
            if s == "{CWD}/node" {
                *s = "{NODE}".into();
            }
        }
    }
    let source = include_str!("fixtures/docs-flat-options.json");
    let expected: Value = serde_json::from_str(source).unwrap();
    assert_eq!(Value::Object(flat), expected);
}
