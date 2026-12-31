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

use modpkg_map_workspaces::{map_virtual_with_options, map_workspaces_with_options};

#[test]
fn invalid_options() {
    for opts in [
        json!({}),
        json!({"pkg":null,"lockfile":null}),
        json!([]),
        json!("foo"),
        json!(1),
        json!(null),
        json!({"pkg":false,"lockfile":false}),
    ] {
        assert_eq!(
            map_workspaces_with_options(&opts).unwrap_err().code,
            "EMAPWORKSPACESPKG"
        );
        assert_eq!(
            map_virtual_with_options(&opts).unwrap_err().code,
            "EMAPWORKSPACESLOCKFILE"
        );
    }
}

// npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js evaluates
// getPatterns before spreading opts.ignore in getGlobOpts.
#[test]
fn workspace_declarations_are_checked_before_ignore_patterns() {
    let root = tempfile::tempdir().unwrap();
    let missing = "Cannot read properties of null (reading 'packages')";
    let pattern = "Cannot read properties of null (reading 'match')";
    for (workspaces, reason) in [
        (json!(null), missing),
        (json!([null]), pattern),
        (json!([{}]), "pattern.match is not a function"),
    ] {
        let pkg = json!({"workspaces":workspaces});
        let lock = json!({"packages":{"":pkg}});
        let options = json!({"cwd":root.path(),"pkg":pkg,"ignore":true});
        let err = map_workspaces_with_options(&options).unwrap_err();
        assert_eq!(err.message, reason);
        let err = map_virtual(&lock, root.path()).unwrap_err();
        assert_eq!(err.message, reason);
    }
    for (ignore, reason) in [
        (json!(true), "(opts.ignore || []) is not iterable"),
        (json!([null]), "invalid pattern"),
    ] {
        let mut options = json!({"cwd":root.path(),"pkg":{},"ignore":ignore});
        let empty = map_workspaces_with_options(&options).unwrap();
        assert!(empty.is_empty());
        options["pkg"]["workspaces"] = json!(["packages/*"]);
        let err = map_workspaces_with_options(&options).unwrap_err();
        assert_eq!(err.message, reason);
    }
}

// npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js virtual()
// defaults a missing packages table before reading the root entry.
#[test]
fn explicit_null_packages_does_not_act_like_an_absent_table() {
    let options = json!({"lockfile":{"packages":null}});
    let error = map_virtual_with_options(&options).unwrap_err();
    assert_eq!(error.message, "Cannot read properties of null (reading '')");
    let locks = [json!({}), json!({"packages":[]}), json!({"packages":false})];
    for lockfile in locks {
        let result = map_virtual_with_options(&json!({"lockfile":lockfile})).unwrap();
        assert!(result.is_empty());
    }
}

// npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js calls
// getPackageName after path.join for each surviving virtual entry.
#[test]
fn null_members_fail_only_when_selected_and_after_joining_the_path() {
    let mut opts = json!({"lockfile":{"packages":{
        "":{"workspaces":["packages/*","!packages/a"]},
        "packages/a":null,
        "packages/b":{"name":null}
    }}});
    let result = map_virtual_with_options(&opts).unwrap();
    assert_eq!(result.into_keys().collect::<Vec<_>>(), ["b"]);
    opts["lockfile"]["packages"][""]["workspaces"] = json!(["packages/*"]);
    let err = map_virtual_with_options(&opts).unwrap_err();
    assert_eq!(err.message, "Cannot read properties of null (reading 'name')");
    opts["cwd"] = true.into();
    let err = map_virtual_with_options(&opts).unwrap_err();
    assert_eq!(err.code, "ERR_INVALID_ARG_TYPE");
}

// npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js passes cwd to
// glob for disk discovery and path.join only for matched virtual entries.
#[test]
fn invalid_cwd_is_checked_at_the_point_of_use() {
    for (cwd, kind) in [
        (json!(true), "type boolean (true)"),
        (json!(42), "type number (42)"),
        (json!(1e21), "type number (1e+21)"),
        (json!({}), "an instance of Object"),
        (json!([]), "an instance of Array"),
    ] {
        let mut opts = json!({"cwd":cwd, "pkg":{}, "lockfile":{"packages":{"a":{}}}});
        assert!(map_workspaces_with_options(&opts).unwrap().is_empty());
        opts["pkg"]["workspaces"] = json!(["b"]);
        let err = map_workspaces_with_options(&opts).unwrap_err();
        assert_eq!(err.message, "opts.cwd.startsWith is not a function");
        opts["lockfile"]["packages"][""] = json!({"workspaces":["b"]});
        assert!(map_virtual_with_options(&opts).unwrap().is_empty());
        opts["lockfile"]["packages"][""] = json!({"workspaces":["a"]});
        let err = map_virtual_with_options(&opts).unwrap_err();
        assert_eq!(err.code, "ERR_INVALID_ARG_TYPE");
        assert!(err.message.ends_with(kind), "{err}");
    }
}

#[test]
fn duplicate_names_and_overlapping_globstars() {
    for (path, patterns) in [
        ("packages/b", json!(["packages/*"])),
        (
            "packages/nested/b",
            json!(["packages/**", "packages/nested/**"]),
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        for dir in ["packages/a", path] {
            create(
                &tmp.path().join(dir),
                &json!({"package.json":r#"{"name":"a"}"#}),
            );
        }
        let err = map_workspaces_with_options(
            &json!({"cwd":tmp.path(),"pkg":{"workspaces":{"packages":patterns}}}),
        )
        .unwrap_err();
        assert_eq!(err.code, "EDUPLICATEWORKSPACE");
        assert!(err.message.contains("package 'a' has conflicts"));
    }
}

#[test]
fn no_cwd_provided() {
    // Change the working directory only in a subprocess. Other tests in this
    // binary can still run concurrently and rely on their own current_dir.
    if std::env::var_os("MODPKG_CWD_TEST_CHILD").is_none() {
        let tmp = tempfile::tempdir().unwrap();
        create(
            &tmp.path().join("packages/a"),
            &json!({"package.json":r#"{"name":"a"}"#}),
        );
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "no_cwd_provided"])
            .current_dir(tmp.path())
            .env("MODPKG_CWD_TEST_CHILD", "1")
            .output()
            .unwrap();
        assert!(child.status.success(), "{child:?}");
        return;
    }
    let cwd = std::env::current_dir().unwrap();
    let disk = map_workspaces_with_options(&json!({"pkg":{"workspaces":["packages/*"]}})).unwrap();
    assert_eq!(disk["a"], cwd.join("packages/a"));
    let virtual_map = map_virtual_with_options(&json!({"lockfile":{"packages":{
        "":{"name":"workspace-simple","workspaces":{"packages":["a","b"]}},
        "a":{"name":"a","version":"1.0.0"}
    }}}))
    .unwrap();
    assert_eq!(virtual_map["a"], cwd.join("a"));
}

#[test]
fn unexpected_read_package_errors() {
    let tmp = tempfile::tempdir().unwrap();
    create(
        tmp.path(),
        &json!({"a":{"package.json":"{"},"b":{"package.json":r#"{"name":"b"}"#}}),
    );
    let opts = json!({"cwd":tmp.path(),"pkg":{"workspaces":{"packages":["a","b"]}}});
    let err = map_workspaces_with_options(&opts).unwrap_err();
    assert_eq!(err.code, "EJSONPARSE");
    assert!(
        err.message.contains(
            &tmp.path()
                .join("a")
                .join("package.json")
                .display()
                .to_string()
        )
    );
    let ignored =
        map_workspaces_with_options(&json!({"ignore":["a"],"cwd":tmp.path(),"pkg":opts["pkg"]}))
            .unwrap();
    assert_eq!(ignored["b"], tmp.path().join("b"));
}

#[test]
fn workspace_manifest_consumes_one_leading_byte_order_mark() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path();
    let member = cwd.join("member");
    let manifest = member.join("package.json");
    let pkg = json!({"workspaces":["member"]});
    fs::create_dir(&member).unwrap();
    fs::write(&manifest, "\u{feff}{\"name\":\"actual\"}").unwrap();
    let members = map_workspaces(&pkg, cwd, &[]).unwrap();
    assert_eq!(members["actual"], member);
    for invalid in ["\u{feff}{", "\u{feff}\u{feff}{}", " \u{feff}{}"] {
        fs::write(&manifest, invalid).unwrap();
        let err = map_workspaces(&pkg, cwd, &[]).unwrap_err();
        assert_eq!(err.code, "EJSONPARSE");
        assert!(err.message.contains(&manifest.display().to_string()));
    }
}

#[test]
fn readding_a_workspace_preserves_the_exclusion_after_a_splice() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path();
    for name in ["a", "b"] {
        let member = cwd.join("packages").join(name);
        fs::create_dir_all(&member).unwrap();
        fs::write(member.join("package.json"), "{}").unwrap();
    }
    for (gap, expected) in [
        (false, json!([["b", "packages/b"]])),
        (true, json!([["a", "packages/a"], ["b", "packages/b"]])),
    ] {
        let mut patterns = vec!["packages/*", "!packages/a"];
        if gap {
            patterns.push("!packages/other");
        }
        patterns.extend(["!packages/a", "packages/a"]);
        let root = json!({"workspaces":patterns});
        let lock = json!({"packages":{"":root,"packages/a":{},"packages/b":{}}});
        let disk = map_workspaces(&root, cwd, &[]).unwrap();
        let virtual_map = map_virtual(&lock, cwd).unwrap();
        snapshot("discovery", disk, &expected, cwd);
        snapshot("lockfile", virtual_map, &expected, cwd);
    }
}

#[test]
fn disk_uses_english_path_order_and_virtual_preserves_lockfile_order() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path();
    let root = json!({"workspaces":["packages/z","packages/*"]});
    let mut lock = json!({"packages":{"":root}});
    for name in ["a.a", "a-a", "a_a", "z"] {
        let key = format!("packages/{name}");
        let member = cwd.join(&key);
        fs::create_dir_all(&member).unwrap();
        fs::write(member.join("package.json"), "{}").unwrap();
        lock["packages"][key] = json!({});
    }
    let disk = map_workspaces(&root, cwd, &[]).unwrap();
    let virtual_map = map_virtual(&lock, cwd).unwrap();
    let names = |map: Workspaces| map.into_keys().collect::<Vec<_>>();
    assert_eq!(names(disk), ["z", "a_a", "a-a", "a.a"]);
    assert_eq!(names(virtual_map), ["z", "a.a", "a-a", "a_a"]);
}

#[test]
fn one_of_extglobs_match_the_same_workspace_segments_on_disk_and_in_locks() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path();
    let root = json!({"workspaces":["@(apps|packages)/@(web|api)", "!@(apps|packages)/api"]});
    let mut lock = json!({"packages":{"":root}});
    for group in ["apps", "other", "packages"] {
        for member in ["api", "web", "worker"] {
            let key = format!("{group}/{member}");
            let dir = cwd.join(&key);
            fs::create_dir_all(&dir).unwrap();
            let pkg = json!({"name":format!("{group}-{member}")});
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
            lock["packages"][key] = pkg;
        }
    }
    let expected = json!([["apps-web", "apps/web"], ["packages-web", "packages/web"]]);
    let disk = map_workspaces(&root, cwd, &[]).unwrap();
    let virtual_map = map_virtual(&lock, cwd).unwrap();
    snapshot("discovery", disk, &expected, cwd);
    snapshot("lockfile", virtual_map, &expected, cwd);
}
