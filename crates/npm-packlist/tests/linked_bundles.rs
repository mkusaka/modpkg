//! npm-packlist test/bundled-{,scoped-}symlink.js and test/callbacks.js.
use modpkg_npm_packlist::packlist_with_callback;
use serde_json::json;
use std::fs;

#[test]
fn callback_receives_files() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = json!({"name":"test"});
    fs::write(dir.path().join("package.json"), pkg.to_string()).unwrap();
    packlist_with_callback(dir.path(), &pkg, |files| {
        assert_eq!(files.unwrap(), ["package.json"])
    });
}

#[cfg(unix)]
#[test]
fn bundled_symlink() {
    use std::os::unix::fs::symlink;
    for (name, target) in [
        ("history", "../../history"),
        ("@npmwombat/history", "../../../history"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("pkg");
        let link = root.join("node_modules").join(name);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        let pkg = json!({"name":"test-package","version":"3.1.4","main":"elf.js","dependencies":{(name):"1.0.0"},"bundleDependencies":[name]});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        fs::write(
            root.join("elf.js"),
            "module.exports = elf => console.log(elf)",
        )
        .unwrap();
        fs::write(root.join(".npmrc"), "packaged=false").unwrap();
        let history = tmp.path().join("history");
        fs::create_dir_all(history.join("lib")).unwrap();
        fs::create_dir_all(history.join("tests")).unwrap();
        fs::write(
            history.join("package.json"),
            json!({"name":name,"version":"1.0.0","main":"index.js","files":["index.js","lib/"]})
                .to_string(),
        )
        .unwrap();
        fs::write(history.join("index.js"), "module.exports = 1").unwrap();
        fs::write(history.join("tests/test.js"), "please do not include me").unwrap();
        symlink("../tests", history.join("lib/linky")).unwrap();
        symlink(target, &link).unwrap();
        let report = modpkg_npm_packlist::packlist_report(&root, &pkg, None, None, &[]).unwrap();
        let member = format!("node_modules/{name}/index.js");
        assert_eq!(
            report.files,
            [
                "elf.js".to_string(),
                member.clone(),
                format!("node_modules/{name}/package.json"),
                "package.json".to_string()
            ]
        );
        let root = root.canonicalize().unwrap();
        assert_eq!(
            fs::read_to_string(report.source(&root, &member).unwrap()).unwrap(),
            "module.exports = 1"
        );
        fs::remove_file(&link).unwrap();
        symlink(&root, &link).unwrap();
        fs::write(root.join("index.js"), "different package").unwrap();
        assert!(report.source(&root, &member).is_err());
    }
}
