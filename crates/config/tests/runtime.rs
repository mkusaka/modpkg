//! @npmcli/config test/index.js and test/definitions/definitions.js.
use modpkg_config::{Config, Source, normalize_cli_flag};
use std::{collections::BTreeMap, fs};

#[test]
fn invalid_hyphen() {
    for flag in ["-ws", "-iwr", "-dd", "-quiet"] {
        let error = normalize_cli_flag(&mut flag.to_owned()).unwrap_err();
        assert!(error.starts_with("EUNKNOWNCONFIG:"));
        assert!(error.contains("single-hyphen"));
        assert!(error.contains(&format!("Did you mean -{flag}?")));
    }
}

#[test]
fn abbreviation() {
    for flag in ["--bef", "--bef=2020-01-01"] {
        assert_eq!(
            normalize_cli_flag(&mut flag.to_owned()).unwrap_err(),
            r#"EUNKNOWNCONFIG: Invalid abbreviated flag "--bef". Did you mean "--before"?"#
        );
    }
    for valid in [
        "--before",
        "--work",
        "--workspace",
        "-glp",
        "--custom-option",
        "--no-optional",
    ] {
        let mut arg = valid.to_owned();
        normalize_cli_flag(&mut arg).unwrap();
        assert_eq!(arg, valid);
    }
    let mut arg = "--ws=false".to_owned();
    normalize_cli_flag(&mut arg).unwrap();
    assert_eq!(arg, "--workspaces=false");
}

#[test]
fn detect_node_gyp() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bin = if cfg!(windows) {
        root.to_owned()
    } else {
        root.join("bin")
    };
    fs::create_dir_all(&bin).unwrap();
    fs::write(
        bin.join(if cfg!(windows) { "node.exe" } else { "node" }),
        "",
    )
    .unwrap();
    let modules = if cfg!(windows) {
        root.join("node_modules")
    } else {
        root.join("lib/node_modules")
    };
    let env = BTreeMap::from([("PATH".into(), bin.to_string_lossy().into_owned())]);
    let load = || {
        Config::load_from(root, &env, &BTreeMap::new(), None)
            .unwrap()
            .display_layers()[&Source::Default]["node-gyp"]
            .clone()
    };
    assert_eq!(load(), "");
    for prefix in [&modules, &modules.join("npm/node_modules")] {
        let gyp = prefix.join("node-gyp/bin/node-gyp.js");
        fs::create_dir_all(gyp.parent().unwrap()).unwrap();
        fs::write(&gyp, "").unwrap();
        assert_eq!(load(), gyp.to_str().unwrap());
    }
}
