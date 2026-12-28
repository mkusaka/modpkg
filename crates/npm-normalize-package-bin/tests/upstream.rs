//! npm/npm-normalize-package-bin v6.0.0 test/{nobin,string,array,object}.js.
//! JSON serialization maps the two RegExp values to {} and omits a function.
//! The Node check restores those values before running the original assertions.
use modpkg_npm_normalize_package_bin::normalize;
use serde_json::Value;

const SOURCE: &str = include_str!("fixtures.json");

fn check(name: &str) {
    let cases: Vec<(String, Value, Value)> = serde_json::from_str(SOURCE).unwrap();
    let (_, mut input, expected) = cases.into_iter().find(|c| c.0 == name).unwrap();
    normalize(&mut input);
    assert_eq!(input, expected, "{name}");
    normalize(&mut input);
    normalize(&mut input);
    assert_eq!(input, expected, "{name}: double sanitize");
}

#[test]
fn nobin_no_bin_in_object() {
    check("nobin/no bin in object");
}

#[test]
fn nobin_empty_string_bin_in_object() {
    check("nobin/empty string bin in object");
}

#[test]
fn nobin_false_bin_in_object() {
    check("nobin/false bin in object");
}

#[test]
fn nobin_null_bin_in_object() {
    check("nobin/null bin in object");
}

#[test]
fn nobin_number_bin() {
    check("nobin/number bin");
}

#[test]
fn array_benign_array() {
    check("array/benign array");
}

#[test]
fn array_conflicting_array() {
    check("array/conflicting array");
}

#[test]
fn array_slashy_array() {
    check("array/slashy array");
}

#[test]
fn array_dotty_array() {
    check("array/dotty array");
}

#[test]
fn array_dotty_array_with_backslashes() {
    check("array/dotty array with backslashes");
}

#[test]
fn object_benign_object() {
    check("object/benign object");
}

#[test]
fn object_empty_and_non_string_targets() {
    check("object/empty and non-string targets");
}

#[test]
fn object_slashy_object() {
    check("object/slashy object");
}

#[test]
fn object_dotty_object() {
    check("object/dotty object");
}

#[test]
fn object_weird_object() {
    check("object/weird object");
}

#[test]
fn object_oddball_keys() {
    check("object/oddball keys");
}

#[test]
fn string_benign_string() {
    check("string/benign string");
}

#[test]
fn string_slashy_string() {
    check("string/slashy string");
}

#[test]
fn string_dotty_string() {
    check("string/dotty string");
}

#[test]
fn string_dotty_string_with_backslashes() {
    check("string/dotty string with backslashes");
}

#[test]
fn string_double_path() {
    check("string/double path");
}

#[test]
fn string_string_with_no_name() {
    check("string/string with no name");
}

#[test]
fn upstream_fixture_matches_pinned_normalizer() {
    let cases: Vec<Value> = serde_json::from_str(SOURCE).unwrap();
    assert_eq!(cases.len(), 22);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let script = r#"
const { createRequire } = require('node:module')
const fromNpm = createRequire(process.argv[1])
const fromPicker = createRequire(fromNpm.resolve('npm-pick-manifest'))
const normalize = fromPicker('npm-normalize-package-bin')
const assert = require('node:assert/strict')
for (const [name, input, expected] of JSON.parse(process.argv[2])) {
  if (name === 'object/weird object') input.bin = /asdf/
  if (name === 'object/empty and non-string targets') {
    input.bin.re = /asdf/
    input.bin.func = function () {}
  }
  assert.deepEqual(normalize(input), expected, name)
  assert.deepEqual(normalize(normalize(input)), expected, name)
}
"#;
        let status = std::process::Command::new("node")
            .arg("-e")
            .arg(script)
            .arg(oracle)
            .arg(SOURCE)
            .status()
            .unwrap();
        assert!(status.success());
    }
}
