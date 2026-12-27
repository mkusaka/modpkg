// Inputs and outputs captured from the pinned Arborist test/script-allowed.js.
// JSON arrays represent upstream Sets and <cwd> denotes the checkout path.
use modpkg_arborist::script_allowed::{matches_file, PolicySource};
use serde_json::{json, Value};

#[test]
fn upstream_script_policy() {
    let cwd = std::env::current_dir().unwrap();
    let mut raw = include_str!("fixtures/policy-cases.json").to_owned();
    // Only native paths get converted. Portable file: specs keep their slashes.
    for suffix in [
        "project/local-pkg.tgz",
        "project",
        "node_modules/sharp",
        "local-pkg",
    ] {
        let path = cwd.join(suffix.replace('/', std::path::MAIN_SEPARATOR_STR));
        let json = serde_json::to_string(&path).unwrap();
        raw = raw.replace(&format!("<cwd>/{suffix}"), &json[1..json.len() - 1]);
    }
    assert!(!raw.contains("<cwd>"));
    let cases: Value = serde_json::from_str(&raw).unwrap();
    let mut failures = vec![];
    for row in cases.as_array().unwrap() {
        for op in row["ops"].as_array().unwrap() {
            let node = &op[1][0];
            let src = PolicySource::from_node(node);
            let arg = &op[1][1];
            let actual = match op[0].as_str().unwrap() {
                "allowed" => json!(src.decision(arg)),
                "getTrustedRegistryIdentity" => json!(src
                    .trusted_identity()
                    .map(|(name, version)| json!({"name":name,"version":version}))),
                "trustedDisplay" => src.trusted_display(node),
                "matchFileOrDir" => json!(matches_file(
                    node["resolved"].as_str().unwrap(),
                    arg["saveSpec"].as_str(),
                    arg["fetchSpec"].as_str()
                )),
                _ => panic!("unknown policy method"),
            };
            if actual != op[2] {
                failures.push(format!(
                    "{} {arg} got {actual}, expected {}",
                    row["line"], op[2]
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
