//! npm ci runs root preinstall after cleanup but before installing packages.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::fs;

#[test]
fn clean_preinstall_preserves_only_regular_non_conflicting_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pkg =
        json!({"name":"project","workspaces":["app"],"scripts":{"preinstall":"node check.cjs"}});
    let app = json!({"name":"app","version":"1.0.0"});
    for (base, manifest) in [("", &pkg), ("app", &app)] {
        let dir = root.join(base);
        fs::create_dir_all(dir.join("node_modules")).unwrap();
        fs::write(dir.join("node_modules/old"), "old").unwrap();
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    }
    let lock = json!({"lockfileVersion":3,"packages":{
        "":pkg,"app":app,"node_modules/app":{"link":true,"resolved":"app"}
    }});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    fs::write(
        root.join("check.cjs"),
        r#"
const fs = require('node:fs')
for (const path of ['node_modules', 'app/node_modules']) {
  if (fs.readdirSync(path).length) throw Error('not clean')
  fs.writeFileSync(path + '/.marker', path)
  fs.writeFileSync(path + '/.package-lock.json', 'invalid')
  if (process.platform !== 'win32') fs.symlinkSync('../package.json', path + '/.link')
}
fs.writeFileSync('node_modules/app', 'conflict')
"#,
    )
    .unwrap();
    Arborist::new(root)
        .with_clean_before_scripts()
        .reify_with_options(
            ReifyOptions {
                run_root_scripts: true,
                ..Default::default()
            },
            |_, _| panic!("workspace link needs no archive"),
        )
        .unwrap();
    for path in ["node_modules", "app/node_modules"] {
        let dir = root.join(path);
        assert_eq!(fs::read_to_string(dir.join(".marker")).unwrap(), path);
        assert!(dir.join(".link").symlink_metadata().is_err());
        assert!(!dir.join("old").exists());
    }
    assert!(root.join("node_modules/app/package.json").is_file());
    assert!(!root.join("app/node_modules/.package-lock.json").exists());
    let hidden: Value =
        serde_json::from_slice(&fs::read(root.join("node_modules/.package-lock.json")).unwrap())
            .unwrap();
    assert_eq!(hidden["packages"]["node_modules/app"]["link"], true);
}
