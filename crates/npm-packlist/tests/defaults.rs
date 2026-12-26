use modpkg_npm_packlist::packlist;
use serde_json::json;
use std::fs;

#[test]
fn npmignore_precedence_and_mandatory_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("lib")).unwrap();
    fs::create_dir(root.join("node_modules")).unwrap();
    for key in [
        "package.json",
        "secret",
        "public",
        "LICENSE",
        "lib/index.js",
        "lib/local",
        "node_modules/test",
        "package-lock.json",
        ".npmrc",
    ] {
        fs::write(root.join(key), "").unwrap();
    }
    fs::write(root.join(".npmignore"), "secret\nLICENSE\npackage.json\n").unwrap();
    fs::write(root.join(".gitignore"), "public\n").unwrap();
    fs::write(root.join("lib/.npmignore"), "local\n").unwrap();
    let mut paths = packlist(root, &json!({})).unwrap();
    paths.sort();
    assert_eq!(paths, ["LICENSE", "lib/index.js", "package.json", "public"]);
    fs::remove_file(root.join(".npmignore")).unwrap();
    let mut paths = packlist(root, &json!({})).unwrap();
    paths.sort();
    assert_eq!(paths, ["LICENSE", "lib/index.js", "package.json", "secret"]);
}
