//! npm/cli test/lib/docs.js, Artistic License 2.0. Expected outputs come from
//! tap-snapshots/test/lib/docs.js.test.cjs, independently of definitions.js.
use serde_json::Value;
use std::process::Command;

fn help(terms: &[&str]) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(tmp.path())
        .env_clear()
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .arg("help")
        .args(terms)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n")
}

#[test]
fn shorthands() {
    let expected = include_str!("fixtures/shorthands.txt").replace("\r\n", "\n");
    assert_eq!(help(&["shorthands"]), expected);
}

#[test]
fn config() {
    let keys: Value = serde_json::from_str(include_str!("fixtures/docs-config.json")).unwrap();
    let rows = modpkg_config::definition::reference().unwrap();
    for (label, filter) in [
        ("all", None),
        ("flattened", Some(true)),
        ("other", Some(false)),
    ] {
        let names = rows
            .iter()
            .filter(|(_, flat)| filter.is_none_or(|expected| expected == *flat))
            .map(|(definition, _)| definition.key.as_str())
            .collect::<Vec<_>>();
        assert_eq!(serde_json::json!(names), keys[label], "{label}");
    }
    // SHA-512 of the upstream "all definitions" snapshot including final LFs.
    let reference = help(&["7", "config"]);
    assert!(reference.contains("#### `global-ignore-file`"));
    let digest = modpkg_ssri::from_data(reference.as_bytes(), "sha512").unwrap();
    assert_eq!(
        digest.hex_digest(),
        concat!(
            "1ac2d8f7a10187d0900dd406de396d31ca4682e2cdf6fc6b5ec354d4476efa14",
            "7621aaf9ea41c169c90cb75733b6e549dd9398ae5601fab36d4684022ebc06c7"
        )
    );
}
