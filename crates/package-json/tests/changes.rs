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
