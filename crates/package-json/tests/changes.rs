//! test/normalize.js and its upstream TAP snapshots at v8.0.0.
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};
use std::fs;

#[test]
fn normalization_changes() {
    let snapshots: Value =
        serde_json::from_str(include_str!("fixtures/normalize-changes.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("bin")).unwrap();
    fs::write(
        dir.path().join("bin/echo"),
        "#!/bin/sh\n\necho \"hello world\"",
    )
    .unwrap();
    let mut tested = 0;
    let mut check = |name: &str, input: Value, output: Value| {
        let mut pkg = PackageJson::create(dir.path());
        pkg.content = input.clone();
        let mut log = Vec::new();
        match name {
            "skipping steps" => pkg.normalize_steps(&[], Some(&mut log)),
            "syncNormalize with opts" => pkg.sync_normalize_with_changes(&mut log),
            _ => pkg.normalize_with_changes(&mut log),
        }
        .unwrap();
        assert_eq!(pkg.content, output, "{name}");
        assert_eq!(json!(log), snapshots[name], "{name}");
        pkg.content = input;
        match name {
            "skipping steps" => pkg.normalize_steps(&[], None),
            "syncNormalize with opts" => pkg.sync_normalize(),
            _ => pkg.normalize(),
        }
        .unwrap();
        assert_eq!(pkg.content, output, "{name}");
        tested += 1;
    };
    let grouped = |prefix: &str, desc: &str| format!("{prefix} {desc}");
    let bundle = "clean up bundleDependencies";
    for (desc, input, expected) in [
        (
            "change name if bundleDependencies is not present",
            json!({"bundledDependencies":[]}),
            json!([]),
        ),
        (
            "dont array-ify if its an array already",
            json!({"bundleDependencies":["a"]}),
            json!(["a"]),
        ),
        (
            "handle bundleDependencies: true with no deps",
            json!({"bundleDependencies":true}),
            json!([]),
        ),
        (
            "handle bundledDependencies: true",
            json!({"bundledDependencies":true,"dependencies":{"a":"1.2.3"}}),
            json!(["a"]),
        ),
        (
            "handle bundleDependencies: true",
            json!({"bundleDependencies":true,"dependencies":{"a":"1.2.3"}}),
            json!(["a"]),
        ),
        (
            "handle bundleDependencies: false",
            json!({"bundleDependencies":false,"dependencies":{"a":"1.2.3"}}),
            json!([]),
        ),
        (
            "handle bundleDependencies object",
            json!({"bundleDependencies":{"a":"1.2.3"},"dependencies":{"a":"1.2.3"}}),
            json!(["a"]),
        ),
    ] {
        let mut output = json!({"bundleDependencies":expected});
        if let Some(deps) = input.get("dependencies") {
            output["dependencies"] = deps.clone()
        }
        check(&grouped(bundle, desc), input, output);
    }
    let overrides = "clean up overrides";
    for (desc, value) in [
        ("empty overrides object", json!({})),
        ("overrides when set to a string", json!("1.0.0")),
        ("overrides when set to an array", json!(["foo"])),
        ("overrides when set to false", json!(false)),
        ("overrides when set to null", Value::Null),
    ] {
        check(
            &format!("{overrides} remove {desc}"),
            json!({"overrides":value}),
            json!({}),
        );
    }
    for (name, data) in [
        (
            "clean up overrides no-op when overrides is absent",
            json!({"name":"no-overrides"}),
        ),
        (
            "clean up overrides preserve a non-empty overrides object as-is",
            json!({"overrides":{"foo":"1.0.0"}}),
        ),
        (
            "skipping steps",
            json!({"_lodash":true,"dependencies":{"a":""},"optionalDependencies":{"a":""},"bundledDependencies":true,"funding":"just a string","scripts":{"test":"./node_modules/.bin/test"},"bin":{"a":["invalid array"]}}),
        ),
    ] {
        check(name, data.clone(), data);
    }
    for (name, input, output) in [
        (
            "clean up scripts delete non-object scripts",
            json!({"scripts":1234}),
            json!({}),
        ),
        (
            "clean up scripts delete non-string script targets",
            json!({"scripts":{"foo":"bar","bar":["baz"],"baz":{"bar":{"foo":"barbaz"}}}}),
            json!({"scripts":{"foo":"bar"}}),
        ),
        (
            "cleanup bins delete string bin when no name",
            json!({"bin":"y"}),
            json!({}),
        ),
        (
            "cleanup bins handle string when a name is set",
            json!({"name":"x","bin":"y"}),
            json!({"name":"x","bin":{"x":"y"}}),
        ),
        (
            "cleanup bins remove non-object bin",
            json!({"bin":1234}),
            json!({}),
        ),
        (
            "cleanup bins remove non-string bin values",
            json!({"bin":{"x":"y","y":1234,"z":{"a":"b"}}}),
            json!({"bin":{"x":"y"}}),
        ),
        (
            "convert funding string to object",
            json!({"funding":"hello"}),
            json!({"funding":{"url":"hello"}}),
        ),
        (
            "directories.bin",
            json!({"name":"bin-test","directories":{"bin":"./bin"}}),
            json!({"name":"bin-test","directories":{"bin":"./bin"},"bin":{"echo":"bin/echo"}}),
        ),
        ("normalize bin", json!({"bin":false}), json!({})),
        (
            "set _id if name and version set",
            json!({"name":"a","version":"1.2.3"}),
            json!({"name":"a","version":"1.2.3","_id":"a@1.2.3"}),
        ),
        (
            "strip _fields",
            json!({"name":"underscore","version":"1.2.3","_lodash":true}),
            json!({"name":"underscore","version":"1.2.3","_id":"underscore@1.2.3"}),
        ),
        (
            "syncNormalize with opts",
            json!({"name":"@npmcli/test","version":"1.0.0-sync","_integrity":"something"}),
            json!({"name":"@npmcli/test","version":"1.0.0-sync","_integrity":"something","_id":"@npmcli/test@1.0.0-sync"}),
        ),
    ] {
        check(name, input, output);
    }
    let optional = json!({"optionalDependencies":{"whowins":"1.2.3-optional"}});
    let prefix = "dedupe optional deps out of regular deps";
    check(
        &grouped(
            prefix,
            "do not create regular deps if only optional specified",
        ),
        optional.clone(),
        optional.clone(),
    );
    for (desc, extra) in [
        ("removing empty dependencies", false),
        ("leaving populated dependencies", true),
    ] {
        let mut output = optional.clone();
        if extra {
            output["dependencies"] = json!({"otherdep":"1.0.0"});
        }
        let mut input = output.clone();
        input["dependencies"]["whowins"] = "1.2.3-prod".into();
        check(
            &format!("{prefix} choose optional deps in conflict, {desc}"),
            input,
            output,
        );
    }
    assert_eq!(tested, snapshots.as_object().unwrap().len());
}

// npm/package-json v8.0.0 test/fix.js "warning for builtin module name".
// The warning uses the original package ID and does not enter changes.
#[test]
fn builtin_module_warning_reports_the_original_id() {
    let message = r#"Package name "fs" conflicts with a Node.js built-in module name"#;
    for (name, step, expected) in [
        ("fs", "fixName", true),
        (" fs ", "fixName", true),
        ("FS", "fixName", false),
        ("fs", "fixNameField", false),
    ] {
        let input = json!({"name":name,"version":"v1.0.0"});
        let mut pkg = PackageJson::from_content(input).unwrap();
        let steps = [step, "fixVersionField"];
        let mut warnings = Vec::new();
        pkg.normalize_steps_with_warnings(&steps, None, |id, msg| {
            warnings.push((id.to_owned(), msg));
        })
        .unwrap();
        if expected {
            let id = format!("{name}@v1.0.0");
            assert_eq!(warnings, [(id, message.to_owned())]);
        } else {
            assert!(warnings.is_empty());
        }
        assert!(pkg.content.get("_id").is_none());
        assert_eq!(pkg.content["version"], "1.0.0");
    }

    let data = json!({"name":"fs","version":"1.0.0"});
    let mut pkg = PackageJson::from_content(data).unwrap();
    let mut changes = Vec::new();
    let mut warnings = Vec::new();
    pkg.fix_with_warnings(true, true, Some(&mut changes), |id, msg| {
        assert_eq!(id, "fs@1.0.0");
        warnings.push(msg);
    })
    .unwrap();
    assert_eq!(warnings, [message]);
    assert!(changes.is_empty());
    assert_eq!(pkg.content["name"], "fs");
}

#[test]
fn strict_name_and_version() {
    let fix = |value, legacy| {
        let mut pkg = PackageJson::from_content(value).unwrap();
        pkg.fix_with(true, legacy)?;
        Ok::<Value, String>(pkg.content)
    };
    for input in [
        json!({"version":"1.0.0"}),
        json!({"name":["@npmcli/test-package"]}),
    ] {
        assert!(
            fix(input, true)
                .unwrap_err()
                .contains("name field must be a string")
        );
    }
    assert!(
        fix(json!({"name":"@npmcli/Test-Package"}), false)
            .unwrap_err()
            .contains("Invalid name")
    );
    assert!(
        fix(json!({"name":"@npmcli/test-package "}), false)
            .unwrap_err()
            .contains("Invalid name")
    );
    assert_eq!(
        fix(json!({"name":"@NPMCLI/Test-Package"}), true).unwrap()["name"],
        "@NPMCLI/Test-Package"
    );
    assert!(
        fix(json!({"name":"pkg","version":"v1.0.0-00"}), false)
            .unwrap_err()
            .contains("Invalid version")
    );
}

// test/fix.js runs each input with and without change tracking.
#[test]
fn fix_changes() {
    let snapshots: Value = serde_json::from_str(include_str!("fixtures/fix-changes.json")).unwrap();
    let mut count = 0;
    for (name, patch) in [
        ("binRefs array", json!({"bin":["@npmcli/test-package"]})),
        ("binRefs empty bin name", json!({"bin":{"/":"test-slash"}})),
        ("binRefs no bin target", json!({"bin":{"test-package":"/"}})),
        ("binRefs scoped name", json!({"bin":"@npmcli/test-package"})),
        (
            "bundleDependencies null",
            json!({"bundleDependencies":null}),
        ),
        (
            "fixDependencies array dependencies",
            json!({"dependencies":["npm@1.0.0",true]}),
        ),
        (
            "fixDependencies false dependencies",
            json!({"dependencies":false}),
        ),
        (
            "fixDependencies git dependency",
            json!({"dependencies":{"npm":"github/npm"}}),
        ),
        (
            "fixDependencies non-string dependency",
            json!({"dependencies":{"npm":true}}),
        ),
        (
            "fixDependencies string dependencies",
            json!({"dependencies":"npm@1.0.0"}),
        ),
        (
            "fixName step allows uppercase in package name",
            json!({"name":"@NPMCLI/Test-Package"}),
        ),
        (
            "fixName step warning for builtin module name",
            json!({"name":"fs"}),
        ),
        (
            "fixNameField scoped package name with whitespace",
            json!({"name":"@npmcli/test-package "}),
        ),
        (
            "fixNameField unscoped package name with whitespace",
            json!({"name":"npmcli-test-package "}),
        ),
        (
            "fixRepositoryField full",
            json!({"repository":"https://github.com/npm/cli"}),
        ),
        (
            "fixRepositoryField object no url",
            json!({"repository":{"shortcut":"github/npm"}}),
        ),
        (
            "fixRepositoryField repositories array",
            json!({"repositories":["github.com/npm/cli"]}),
        ),
        (
            "fixRepositoryField shortcut",
            json!({"repository":"npm/cli"}),
        ),
        ("fixVersionField none", json!({})),
        ("fixVersionField unclean", json!({"version":"v1.0.0"})),
        ("scriptpath falsy scripts", json!({"scripts":0})),
        ("scriptpath no scripts", json!({})),
        (
            "scriptpath non-object script entry",
            json!({"scripts":{"test":["asdf"]}}),
        ),
        (
            "scriptpath non-object scripts",
            json!({"scripts":"@npmcli/test-package"}),
        ),
        (
            "scriptpath strips node_modules/.bin",
            json!({"scripts":{"test":"./node_modules/.bin/test-script"}}),
        ),
    ] {
        let mut original = json!({"name":"@npmcli/test-package","version":"1.0.0","scripts":{},"repository":{"type":"git","url":"git+https://github.com/npm/cli.git"}});
        let fields = original.as_object_mut().unwrap();
        if name == "fixVersionField none" {
            fields.shift_remove("version");
        }
        if name == "scriptpath no scripts" {
            fields.shift_remove("scripts");
        }
        fields.extend(patch.as_object().unwrap().clone());
        let mut pkg = PackageJson::from_content(original.clone()).unwrap();
        let mut changes = vec![];
        let strict = name.starts_with("fixName step");
        pkg.fix_with_changes(strict, strict, Some(&mut changes))
            .unwrap();
        assert_eq!(json!(changes), snapshots[name], "{name}");
        let expected = pkg.content;
        pkg.content = original;
        pkg.fix_with(strict, strict).unwrap();
        assert_eq!(pkg.content, expected, "{name}");
        match name {
            "fixVersionField none" => assert_eq!(expected["version"], ""),
            "binRefs array" | "binRefs scoped name" => assert_eq!(
                expected["bin"],
                json!({"test-package":"@npmcli/test-package"})
            ),
            "scriptpath strips node_modules/.bin" => {
                assert_eq!(expected["scripts"], json!({"test":"test-script"}))
            }
            "scriptpath non-object script entry" => assert_eq!(expected["scripts"], json!({})),
            "scriptpath no scripts"
            | "scriptpath non-object scripts"
            | "scriptpath falsy scripts" => assert!(expected.get("scripts").is_none()),
            "bundleDependencies null" => assert!(expected.get("bundleDependencies").is_none()),
            "binRefs empty bin name" | "binRefs no bin target" => {
                assert!(expected.get("bin").is_none())
            }
            "fixNameField scoped package name with whitespace" => {
                assert_eq!(expected["name"], "@npmcli/test-package")
            }
            "fixNameField unscoped package name with whitespace" => {
                assert_eq!(expected["name"], "npmcli-test-package")
            }
            "fixName step warning for builtin module name" => assert_eq!(expected["name"], "fs"),
            "fixName step allows uppercase in package name" => {
                assert_eq!(expected["name"], "@NPMCLI/Test-Package")
            }
            "fixVersionField unclean" => assert_eq!(expected["version"], "1.0.0"),
            "fixRepositoryField repositories array" => assert_eq!(
                expected["repository"],
                json!({"type":"git","url":"github.com/npm/cli"})
            ),
            "fixRepositoryField shortcut" | "fixRepositoryField full" => assert_eq!(
                expected["repository"],
                json!({"type":"git","url":"git+https://github.com/npm/cli.git"})
            ),
            "fixRepositoryField object no url" => {
                assert_eq!(expected["repository"], json!({"shortcut":"github/npm"}))
            }
            "fixDependencies string dependencies" | "fixDependencies array dependencies" => {
                assert_eq!(expected["dependencies"], json!({"npm":"1.0.0"}))
            }
            "fixDependencies false dependencies" | "fixDependencies non-string dependency" => {
                assert!(expected.get("dependencies").is_none())
            }
            "fixDependencies git dependency" => {
                assert_eq!(expected["dependencies"], json!({"npm":"github:github/npm"}))
            }
            _ => panic!("missing output assertion for {name}"),
        }
        count += 1;
    }
    assert_eq!(count, snapshots.as_object().unwrap().len());
}

#[test]
fn fix_errors() {
    let invalid = "Invalid name";
    let array = json!(["@npmcli/invalid-test-package"]);
    for (name, strict, legacy, message) in [
        (json!("@npmcli/test-package/extra"), false, false, invalid),
        (json!(".@npmcli/test-package"), false, false, invalid),
        (json!("node_modules"), false, false, invalid),
        (json!("favicon.ico"), false, false, invalid),
        (array, false, false, "string"),
        (json!("@npmcli%2ftest-package"), false, false, invalid),
        (json!("@npmcli/Test-Package"), true, false, invalid),
        (json!("@npmcli/test-package "), true, false, invalid),
        (json!(".invalid-name"), true, true, invalid),
        (
            json!("@npmcli/test-package"),
            true,
            false,
            "Invalid version",
        ),
    ] {
        let mut input = json!({
            "name":name,"version":"1.0.0","scripts":{},
            "repository":{"type":"git","url":"git+https://github.com/npm/cli.git"}
        });
        if message == "Invalid version" {
            input["version"] = "v1.0.0-00".into();
        }
        for tracked in [true, false] {
            let mut pkg = PackageJson::from_content(input.clone()).unwrap();
            let mut changes = Vec::new();
            let log = tracked.then_some(&mut changes);
            let err = pkg.fix_with_changes(strict, legacy, log).unwrap_err();
            assert!(err.contains(message), "{name}: {err}");
        }
    }
}

// npm/cli 7acc3775 node_modules/@npmcli/package-json/lib/normalize.js.
// These extend the cleanup bins cases in @npmcli/package-json test/normalize.js.
#[test]
fn bin_edits_revisit_renamed_targets_in_key_order() {
    let source = include_str!("fixtures/bin-changes.json");
    let cases: Vec<(Value, Value, Vec<String>)> = serde_json::from_str(source).unwrap();
    assert_eq!(cases.len(), 9);
    for (input, expected, log) in cases {
        let mut pkg = PackageJson::from_content(input.clone()).unwrap();
        let mut changes = Vec::new();
        pkg.normalize_steps(&["bin"], Some(&mut changes)).unwrap();
        assert_eq!(pkg.content.to_string(), expected.to_string(), "{input}");
        assert_eq!(changes, log, "{input}");
        let mut untracked = PackageJson::from_content(input).unwrap();
        untracked.normalize_steps(&["bin"], None).unwrap();
        assert_eq!(untracked.content.to_string(), expected.to_string());
    }
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let script = r#"
const Pkg = require('node:module').createRequire(process.argv[1])('@npmcli/package-json')
const assert = require('node:assert/strict')
async function check () {
  for (const [input, expected, log] of JSON.parse(process.argv[2])) {
    const changes = []
    const pkg = new Pkg().fromContent(input)
    await pkg.normalize({ steps: ['bin'], changes })
    assert.equal(JSON.stringify(pkg.content), JSON.stringify(expected))
    assert.deepEqual(changes, log)
  }
}
check().catch(err => { console.error(err); process.exitCode = 1 })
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

#[test]
fn bin_directory_glob_includes_subdirectories_and_preserves_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("bin/sub")).unwrap();
    for file in ["bin/foo", "bin/.hidden", "bin/sub/bar"] {
        fs::write(root.join(file), "").unwrap();
    }
    fs::write(root.join("package.json"), "{}").unwrap();
    let mut cases = Vec::new();
    for (raw, prefix) in [
        ("bin", "bin"),
        ("./bin/", "bin/"),
        ("../bin", "bin"),
        ("/bin", "bin"),
        ("tools:..:bin", "bin"),
        (r"tools\..\bin", "bin"),
    ] {
        let input = json!({"directories":{"bin":raw},"bin":false});
        let expected = json!({
            "directories":{"bin":raw},
            "bin":{
                "sub":format!("{prefix}/sub"),
                "foo":format!("{prefix}/foo"),
                "bar":format!("{prefix}/sub/bar")
            }
        });
        let mut pkg = PackageJson::create(root);
        pkg.content = input.clone();
        let result = pkg.normalize_steps(&["binDir"], None);
        if matches!(raw, "../bin" | "/bin") {
            assert_eq!(result.unwrap_err(), "Invalid directories.bin");
        } else {
            result.unwrap();
            assert_eq!(pkg.content, expected, "{raw}");
        }
        fs::write(root.join("package.json"), input.to_string()).unwrap();
        let steps = Some(&["binDir"][..]);
        let prepared = PackageJson::prepare_with_steps(root, root, steps, |_, _| {}).unwrap();
        assert_eq!(prepared.content, expected, "{raw}");
        cases.push((input, expected));
    }
    fs::write(root.join("package.json"), "{}").unwrap();
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let script = r#"
const Pkg = require('node:module').createRequire(process.argv[1])('@npmcli/package-json')
const assert = require('node:assert/strict')
async function check () {
  for (const [input, expected] of JSON.parse(process.argv[3])) {
    const pkg = await Pkg.load(process.argv[2])
    Object.assign(pkg.content, input)
    await pkg.normalize({ steps: ['binDir'] })
    assert.deepEqual(JSON.parse(JSON.stringify(pkg.content)), expected)
  }
}
check().catch(err => { console.error(err); process.exitCode = 1 })
"#;
        let status = std::process::Command::new("node")
            .arg("-e")
            .arg(script)
            .arg(oracle)
            .arg(root)
            .arg(serde_json::to_string(&cases).unwrap())
            .status()
            .unwrap();
        assert!(status.success());
    }
}
