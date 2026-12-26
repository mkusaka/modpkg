//! Test inputs and ordered snapshots from test.js and test.virtual.js.
use modpkg_map_workspaces::{Workspaces, map_virtual, map_workspaces};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn create(path: &Path, tree: &Value) {
    if let Some(text) = tree.as_str() {
        fs::write(path, text).unwrap();
        return;
    }
    if let Some(target) = tree.get("symlink") {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target.as_str().unwrap(), path).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_file(target.as_str().unwrap(), path).unwrap();
        return;
    }
    fs::create_dir_all(path).unwrap();
    for (name, entry) in tree.as_object().unwrap() {
        create(&path.join(name), entry);
    }
}

fn snapshot(title: &str, result: Workspaces, expected: &Value, cwd: &Path) {
    let actual: Vec<_> = result
        .iter()
        .map(|(name, path)| {
            json!([
                name,
                path.strip_prefix(cwd)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/")
            ])
        })
        .collect();
    assert_eq!(&Value::Array(actual), expected, "{title}");
}

#[test]
fn disk_workspaces() {
    let cases: Value = serde_json::from_str(include_str!("test.json")).unwrap();
    for (title, case) in cases.as_object().unwrap() {
        let cwd = tempfile::tempdir().unwrap();
        create(cwd.path(), &case["tree"]);
        let ignore: Vec<&str> = case["ignore"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| v.as_str().unwrap())
            .collect();
        let result = map_workspaces(&case["pkg"], cwd.path(), &ignore).unwrap();
        snapshot(title, result, &case["expected"], cwd.path());
    }
}

#[test]
fn virtual_workspaces() {
    let cases: Value = serde_json::from_str(include_str!("test.virtual.json")).unwrap();
    for (title, case) in cases.as_object().unwrap() {
        let cwd = Path::new("test");
        let result = map_virtual(&case["lockfile"], cwd).unwrap();
        snapshot(title, result, &case["expected"], cwd);
    }
}

#[test]
fn duplicate_names() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let mut expected = String::from("must not have multiple workspaces with the same name");
    for (name, dirs) in [("a", ["a", "b", "c"].as_slice()), ("b", &["d", "e"])] {
        expected.push_str(&format!(
            "\npackage '{name}' has conflicts in the following paths:"
        ));
        for folder in dirs {
            let path = cwd.join("packages").join(folder);
            create(
                &path,
                &json!({"package.json":json!({"name":name}).to_string()}),
            );
            expected.push_str(&format!("\n    {}", path.display()));
        }
    }
    let err = map_workspaces(&json!({"workspaces":["packages/*"]}), cwd, &[]).unwrap_err();
    assert_eq!(err.code, "EDUPLICATEWORKSPACE");
    assert_eq!(err.message, expected);
}

#[test]
fn invalid_inputs() {
    let cwd = Path::new(".");
    assert_eq!(
        map_virtual(&Value::Null, cwd).unwrap_err().code,
        "EMAPWORKSPACESLOCKFILE"
    );
    assert_eq!(
        map_workspaces(&Value::Null, cwd, &[]).unwrap_err().code,
        "EMAPWORKSPACESPKG"
    );
    for v in [json!(1), json!("foo"), json!({})] {
        assert!(map_virtual(&v, cwd).unwrap().is_empty());
        assert!(map_workspaces(&v, cwd, &[]).unwrap().is_empty());
    }
    for v in [
        json!({"packages":"*"}),
        json!("packages/*"),
        json!({}),
        json!(""),
        json!(0),
    ] {
        assert_eq!(
            map_workspaces(&json!({"workspaces":v}), cwd, &[])
                .unwrap_err()
                .code,
            "EWORKSPACESCONFIG"
        );
    }
}

#[cfg(unix)]
#[test]
fn reject_external_manifest_links() {
    let root = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let manifest = external.path().join("package.json");
    fs::write(&manifest, "{}").unwrap();
    fs::create_dir(root.path().join("a")).unwrap();
    std::os::unix::fs::symlink(manifest, root.path().join("a/package.json")).unwrap();
    assert_eq!(
        map_workspaces(&json!({"workspaces":["a"]}), root.path(), &[])
            .unwrap_err()
            .code,
        "EINVALIDLOCATION"
    );
}
