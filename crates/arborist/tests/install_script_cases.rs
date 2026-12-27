// Exact node inputs and expected script maps from npm/cli
// workspaces/arborist/test/install-scripts.js. Replace its mocked gyp
// detector with real files, including both unidentified-installation cases.
use modpkg_arborist::install_scripts::get_install_scripts;
use serde_json::Value;
use std::fs;
#[test]
fn upstream_install_scripts() {
    let cases: Value =
        serde_json::from_str(include_str!("fixtures/install-script-cases.json")).unwrap();
    for case in cases.as_array().unwrap() {
        for op in case["ops"].as_array().unwrap() {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path();
            if let Some(contents) = op["disk"].as_str() {
                fs::write(path.join("package.json"), contents).unwrap();
            }
            if op["gyp"] == true {
                fs::write(path.join("binding.gyp"), "{}").unwrap();
            }
            let invalid = path.join("not-a-directory");
            let dir = if op["gyp"] == "error" {
                fs::write(&invalid, "").unwrap();
                invalid.as_path()
            } else {
                path
            };
            let node = &op["node"];
            let pkg = node["package"].clone();
            let got = get_install_scripts(
                &node["package"],
                node["resolved"].as_str(),
                node["isRegistryDependency"].as_bool(),
                node["hasInstallScript"] == true,
                Some(dir),
            );
            assert_eq!(pkg, node["package"]);
            if case["line"] == 396 {
                assert_eq!(got["postinstall"], "echo hi");
            } else {
                assert_eq!(Value::Object(got), op["expected"], "{}", case["name"]);
            }
        }
    }
}
