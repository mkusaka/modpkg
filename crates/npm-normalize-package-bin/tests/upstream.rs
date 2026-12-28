//! npm/npm-normalize-package-bin v6.0.0 test/{nobin,string,array,object}.js.
//! JSON serialization maps the two RegExp values to {} and omits a function.
//! The Node check restores those values before running the original assertions.
use modpkg_npm_normalize_package_bin::normalize;
use serde_json::Value;

#[test]
fn upstream_normalization_and_repeat_calls() {
    let source = include_str!("fixtures.json");
    let cases: Vec<(String, Value, Value)> = serde_json::from_str(source).unwrap();
    assert_eq!(cases.len(), 22);
    for (name, mut input, expected) in cases {
        normalize(&mut input);
        assert_eq!(input, expected, "{name}");
        normalize(&mut input);
        normalize(&mut input);
        assert_eq!(input, expected, "{name}: double sanitize");
    }

    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let script = r#"
const normalize = require('node:module').createRequire(process.argv[1])('npm-normalize-package-bin')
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
            .arg(source)
            .status()
            .unwrap();
        assert!(status.success());
    }
}
