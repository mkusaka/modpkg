//! Translated @npmcli/package-json v8.0.0 test/normalize.js and test/fix.js.
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};
use std::path::Path;

fn fixture(data: Value) -> PackageJson {
    let mut pkg = PackageJson::create(Path::new("."));
    pkg.content = data;
    pkg
}

fn normalize(data: Value) -> Value {
    let mut pkg = fixture(data);
    pkg.normalize().unwrap();
    pkg.content
}

// @npmcli/package-json v8.0.0 lib/normalize.js bin array reduction.
// A bad path fails before assignment. Object values are handled separately.
#[test]
fn bin_arrays_require_string_paths_before_assigning_converted_keys() {
    for (item, received) in [
        (Value::Null, "null"),
        (json!(false), "type boolean (false)"),
        (json!(1.5), "type number (1.5)"),
        (json!(-0.0), "type number (-0)"),
        (json!(1e-7), "type number (1e-7)"),
        (json!(1e21), "type number (1e+21)"),
        (json!([]), "an instance of Array"),
        (json!({}), "an instance of Object"),
    ] {
        let input = json!({"bin":["bin/first",item,"bin/last"]});
        let mut pkg = fixture(input.clone());
        let mut changes = Vec::new();
        let error = pkg
            .normalize_steps(&["bin"], Some(&mut changes))
            .unwrap_err();
        assert_eq!(
            error,
            format!(r#"The "path" argument must be of type string. Received {received}"#)
        );
        assert_eq!(pkg.content, input);
        assert_eq!(changes, [r#""bin" was converted to an object"#]);
    }
    let pkg = normalize(json!({"bin":{"bad":false,"ok":"./bin/good"}}));
    assert_eq!(pkg["bin"], json!({"ok":"bin/good"}));
}

#[test]
fn cleanup_bundle_dependencies() {
    for (input, expected) in [
        (json!({"bundledDependencies":[]}), json!([])),
        (json!({"bundleDependencies":["a"]}), json!(["a"])),
        (
            json!({"bundledDependencies":true,"dependencies":{"a":"1.2.3"}}),
            json!(["a"]),
        ),
        (
            json!({"bundleDependencies":true,"dependencies":{"a":"1.2.3"}}),
            json!(["a"]),
        ),
        (json!({"bundleDependencies":true}), json!([])),
        (
            json!({"bundleDependencies":false,"dependencies":{"a":"1.2.3"}}),
            json!([]),
        ),
        (
            json!({"bundleDependencies":{"a":"1.2.3"},"dependencies":{"a":"1.2.3"}}),
            json!(["a"]),
        ),
    ] {
        let result = normalize(input);
        assert_eq!(result["bundleDependencies"], expected);
        assert!(result.get("bundledDependencies").is_none());
    }
}

#[test]
fn cleanup_overrides() {
    let valid = json!({"overrides":{"foo":"1.0.0"}});
    assert_eq!(normalize(valid.clone()), valid);
    for bad in [
        json!({}),
        json!(null),
        json!("abc"),
        json!([]),
        json!(false),
    ] {
        assert_eq!(normalize(json!({"overrides":bad})), json!({}));
    }
}

#[test]
fn cleanup_scripts_funding_and_bins() {
    for (before, after) in [
        (json!({"scripts":1234}), json!({})),
        (
            json!({"scripts":{"foo":"bar","bar":["baz"],"baz":{"bar":{"foo":"barbaz"}}}}),
            json!({"scripts":{"foo":"bar"}}),
        ),
        (
            json!({"funding":"hello"}),
            json!({"funding":{"url":"hello"}}),
        ),
        (
            json!({"name":"x","bin":"y"}),
            json!({"name":"x","bin":{"x":"y"}}),
        ),
        (json!({"bin":"y"}), json!({})),
        (json!({"bin":1234}), json!({})),
        (json!({"bin":false}), json!({})),
        (
            json!({"bin":{"x":"y","y":1234,"z":{"a":"b"}}}),
            json!({"bin":{"x":"y"}}),
        ),
    ] {
        assert_eq!(normalize(before), after)
    }
}

#[test]
fn expand_bin_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let mut pkg = PackageJson::create(tmp.path());
    pkg.content = json!({"name":"bin-test","directories":{"bin":"./bin"}});
    std::fs::create_dir(tmp.path().join("bin")).unwrap();
    std::fs::write(
        tmp.path().join("bin/echo"),
        "#!/bin/sh\n\necho \"hello world\"",
    )
    .unwrap();
    pkg.normalize().unwrap();
    assert_eq!(pkg.content["bin"], json!({"echo":"bin/echo"}));
    pkg.content = json!({"directories":{"bin":"../"}});
    assert!(pkg.normalize().is_err());
}

#[test]
fn prepare_clamps_bin_directory_to_the_package_root() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("project");
    std::fs::create_dir_all(root.join("bin")).unwrap();
    std::fs::write(root.join("bin/echo"), "inside").unwrap();
    std::fs::write(parent.path().join("outside"), "outside").unwrap();
    for raw in ["../", "..", "./", "/"] {
        let input = json!({"directories":{"bin":raw}});
        std::fs::write(root.join("package.json"), input.to_string()).unwrap();
        let pkg =
            PackageJson::prepare_with_steps(&root, &root, Some(&["binDir"]), |_, _| {}).unwrap();
        assert_eq!(
            pkg.content["bin"],
            json!({"bin":"/bin","echo":"/bin/echo","package.json":"/package.json"}),
            "{raw}"
        );
    }
}

#[test]
fn dedupe_optional_and_set_id() {
    assert_eq!(
        normalize(json!({"dependencies":{"a":"1"},"optionalDependencies":{"a":"2"}})),
        json!({"optionalDependencies":{"a":"2"}})
    );
    assert_eq!(
        normalize(json!({"dependencies":{"a":"1","b":"3"},"optionalDependencies":{"a":"2"}})),
        json!({"dependencies":{"b":"3"},"optionalDependencies":{"a":"2"}})
    );
    let mut pkg =
        fixture(json!({"name":"@npmcli/test","version":"1.0.0-sync","_integrity":"something"}));
    pkg.sync_normalize().unwrap();
    assert_eq!(pkg.content["_id"], "@npmcli/test@1.0.0-sync");
    assert_eq!(pkg.content["_integrity"], "something");
    pkg.normalize().unwrap();
    assert!(pkg.content.get("_integrity").is_none());
}

#[test]
fn fix_name_and_version() {
    for name in [
        "@npmcli/test-package/extra",
        ".@npmcli/test-package",
        "node_modules",
        "favicon.ico",
        "@npmcli%2ftest-package",
    ] {
        assert!(
            fixture(json!({"name":name}))
                .fix()
                .unwrap_err()
                .contains("Invalid name")
        );
    }
    assert!(
        fixture(json!({"name":["foo"]}))
            .fix()
            .unwrap_err()
            .contains("string")
    );
    for name in ["@npmcli/test-package ", "npmcli-test-package "] {
        let mut pkg = fixture(json!({"name":name,"version":"v1.0.0"}));
        pkg.fix().unwrap();
        assert_eq!(pkg.content["name"], name.trim());
        assert_eq!(pkg.content["version"], "1.0.0");
    }
}

// npm/package-json v8.0.0 lib/normalize.js syncSteps and test/fix-name.js.
#[test]
fn selected_name_fixes_use_ecmascript_whitespace() {
    let padded = "\u{feff}\u{a0}@team/tool\u{2029}\u{feff}";
    for step in ["fixName", "fixNameField"] {
        for (name, expected) in [(padded, "@team/tool"), ("\u{feff}", "")] {
            let mut pkg = fixture(json!({"name":name,"version":"v1.0.0"}));
            let mut changes = Vec::new();
            pkg.normalize_steps(&[step], Some(&mut changes)).unwrap();
            assert_eq!(pkg.content, json!({"name":expected,"version":"v1.0.0"}));
            assert_eq!(changes, [r#"Whitespace was trimmed from "name""#]);
        }
        for name in ["\u{85}name", "name\u{85}", "a\u{feff}b"] {
            let mut pkg = fixture(json!({"name":name}));
            let error = pkg.normalize_steps(&[step], None).unwrap_err();
            assert!(error.starts_with("Invalid name:"), "{error}");
        }
    }
    let mut strict = fixture(json!({"name":padded}));
    let error = strict.fix_with(true, true).unwrap_err();
    assert!(error.starts_with("Invalid name:"), "{error}");
}

#[test]
fn fix_repository_and_dependencies() {
    for repo in ["npm/cli", "https://github.com/npm/cli"] {
        let mut pkg = fixture(json!({"repository":repo}));
        pkg.fix().unwrap();
        assert_eq!(
            pkg.content["repository"],
            json!({"type":"git","url":"git+https://github.com/npm/cli.git"})
        );
    }
    for (before, after) in [
        (json!("npm@1.0.0"), json!({"npm":"1.0.0"})),
        (json!(["npm@1.0.0", true]), json!({"npm":"1.0.0"})),
        (
            json!({"npm":"github/npm"}),
            json!({"npm":"github:github/npm"}),
        ),
    ] {
        let mut pkg = fixture(json!({"dependencies":before}));
        pkg.fix().unwrap();
        assert_eq!(pkg.content["dependencies"], after);
    }
    for bad in [json!(false), json!({"npm":true})] {
        let mut pkg = fixture(json!({"dependencies":bad}));
        pkg.fix().unwrap();
        assert!(pkg.content.get("dependencies").is_none());
    }
}

#[test]
fn fix_name_legacy_case_and_reserved_names() {
    // npm/package-json test/fix-name.js, with allowLegacyCase enabled.
    for name in ["@npmcli/test-package", "fs", "@NPMCLI/Test-Package"] {
        let mut pkg = fixture(json!({"name":name,"version":"1.0.0"}));
        pkg.fix().unwrap();
        assert_eq!(pkg.content["name"], name);
    }
    for name in [
        ".npmcli-test-package",
        "@npmcli/test/package/extra",
        "node_modules",
        "favicon.ico",
    ] {
        let mut pkg = fixture(json!({"name":name,"version":"1.0.0"}));
        assert!(pkg.fix().unwrap_err().contains("Invalid name"));
    }
    let mut pkg = fixture(json!({"name":["@npmcli/invalid-test-package"],"version":"1.0.0"}));
    assert!(
        pkg.fix()
            .unwrap_err()
            .contains("name field must be a string")
    );
}

#[test]
fn cannot_normalize_without_content() {
    let mut pkg = fixture(Value::Null);
    assert!(
        pkg.normalize()
            .unwrap_err()
            .contains("Can not normalize without content")
    );
}

#[test]
fn preserve_indentation_and_line_endings() {
    // test/normalize.js, "preserve indentation". Verify the saved text
    // because formatting metadata is private to the Rust manifest.
    let tmp = tempfile::tempdir().unwrap();
    for newline in ["\n", "\r\n", "\n\n", "\r\n\r\n"] {
        for indent in ["", "  ", "\t", " \t \t "] {
            let nl = if indent.is_empty() { "" } else { newline };
            let space = if indent.is_empty() { "" } else { " " };
            let input = format!(
                "{{{nl}{indent}\"name\":{space}\"object\",{nl}{indent}\"version\":{space}\"1.2.3\"{nl}}}"
            );
            let expected = format!(
                "{{{nl}{indent}\"name\":{space}\"object\",{nl}{indent}\"version\":{space}\"1.2.3\",{nl}{indent}\"_id\":{space}\"object@1.2.3\"{nl}}}{nl}"
            );
            let path = tmp.path().join("package.json");
            std::fs::write(&path, input).unwrap();
            let mut pkg = PackageJson::load(tmp.path()).unwrap();
            pkg.normalize().unwrap();
            pkg.save().unwrap();
            assert_eq!(std::fs::read_to_string(path).unwrap(), expected);
        }
    }
}

#[test]
fn normalize_optional_only_and_strip_internal_keys() {
    let mut pkg = fixture(json!({
        "name":"underscore","version":"1.2.3","_lodash":true,
        "optionalDependencies":{"a":"1.2.3"},"bin":false
    }));
    pkg.normalize().unwrap();
    assert_eq!(
        pkg.content,
        json!({
            "name":"underscore","version":"1.2.3","_id":"underscore@1.2.3",
            "optionalDependencies":{"a":"1.2.3"}
        })
    );
}

// npm/package-json v8.0.0 lib/normalize.js scriptpath. The upstream
// regexp also strips xbin and /bin here. Only rewrite the actual .bin
// directory so fixing a manifest cannot redirect another command to PATH.
#[test]
fn scriptpath_only_removes_the_literal_bin_directory() {
    let input = json!({"scripts":{
        "a":"./node_modules/.bin/tool",
        "b":r".\node_modules\.bin\tool",
        "c":"node_modules/xbin/tool",
        "d":"node_modules//bin/tool",
        "e":"node_modules/😀bin/tool"
    }});
    let mut pkg = fixture(input.clone());
    pkg.normalize_steps(&["scripts"], None).unwrap();
    assert_eq!(pkg.content["scripts"], input["scripts"]);
    let mut changes = Vec::new();
    pkg.normalize_steps(&["scriptpath"], Some(&mut changes))
        .unwrap();
    for key in ["a", "b"] {
        assert_eq!(pkg.content["scripts"][key], "tool");
    }
    for key in ["c", "d", "e"] {
        assert_eq!(pkg.content["scripts"][key], input["scripts"][key]);
    }
    assert_eq!(changes.len(), 2);
}

// Extend @npmcli/package-json v8.0.0 test/normalize.js script cleanup.
#[test]
fn script_arrays_preserve_indices_and_report_changes_in_enumeration_order() {
    let input = json!({"scripts":["./node_modules/.bin/run",0,"test",null]});
    let mut pkg = fixture(input.clone());
    assert_eq!(
        normalize(input)["scripts"],
        json!(["./node_modules/.bin/run", null, "test", null])
    );
    let mut changes = Vec::new();
    pkg.normalize_steps(&["scriptpath"], Some(&mut changes))
        .unwrap();
    assert_eq!(pkg.content["scripts"], json!(["run", null, "test", null]));
    assert_eq!(
        changes,
        [
            r#"scripts entry "0" was fixed to remove node_modules/.bin reference"#,
            r#"Invalid scripts."1" was removed"#,
            r#"Invalid scripts."3" was removed"#,
        ]
    );
    for scripts in [Value::Null, json!([])] {
        let result = normalize(json!({"scripts":scripts}));
        assert_eq!(result.get("scripts"), Some(&scripts));
    }
}

#[test]
fn fix_scripts_and_bundle_metadata() {
    for input in [
        json!({}),
        json!({"scripts":"@npmcli/test-package"}),
        json!({"scripts":0}),
        json!({"bundleDependencies":null}),
    ] {
        let mut pkg = fixture(input);
        pkg.fix().unwrap();
        assert!(pkg.content.get("scripts").is_none());
        assert!(pkg.content.get("bundleDependencies").is_none());
        assert_eq!(pkg.content["version"], "");
    }
    for (scripts, expected) in [
        (json!({"test":["asdf"]}), json!({})),
        (
            json!({"test":"./node_modules/.bin/test-script"}),
            json!({"test":"test-script"}),
        ),
    ] {
        let mut pkg = fixture(json!({"scripts":scripts}));
        pkg.fix().unwrap();
        assert_eq!(pkg.content["scripts"], expected);
    }
}

#[test]
fn fix_bin_refs() {
    for bin in [
        json!("@npmcli/test-package"),
        json!(["@npmcli/test-package"]),
    ] {
        let mut pkg = fixture(json!({"name":"@npmcli/test-package","bin":bin}));
        pkg.fix().unwrap();
        assert_eq!(
            pkg.content["bin"],
            json!({"test-package":"@npmcli/test-package"})
        );
    }
    for bin in [json!({"test-package":"/"}), json!({"/":"test-slash"})] {
        let mut pkg = fixture(json!({"name":"@npmcli/test-package","bin":bin}));
        pkg.fix().unwrap();
        assert!(pkg.content.get("bin").is_none());
    }
}

#[test]
fn fix_repository_array_and_missing_url() {
    for (data, expected) in [
        (
            json!({"repositories":["github.com/npm/cli"]}),
            json!({"type":"git","url":"github.com/npm/cli"}),
        ),
        (
            json!({"repository":{"shortcut":"github/npm"}}),
            json!({"shortcut":"github/npm"}),
        ),
    ] {
        let mut pkg = fixture(data);
        pkg.fix().unwrap();
        assert_eq!(pkg.content["repository"], expected);
    }
}

// Extend @npmcli/package-json ebc5daff test/normalize.js:47,57,86.
// Numeric package names use Object.keys order only for object expansion.
#[test]
fn bundle_dependency_keys_follow_javascript_index_order() {
    let deps = json!({
        "z":"1", "10":"1", "01":"1", "4294967295":"1",
        "2":"1", "4294967294":"1", "0":"1", "a":"1"
    });
    let expected = json!(["0", "2", "10", "4294967294", "z", "01", "4294967295", "a"]);
    for input in [
        json!({"bundleDependencies":true,"dependencies":deps}),
        json!({"bundledDependencies":true,"dependencies":deps}),
        json!({"bundleDependencies":deps}),
    ] {
        let mut pkg = fixture(input);
        pkg.sync_normalize().unwrap();
        assert_eq!(pkg.content["bundleDependencies"], expected);
        assert!(pkg.content.get("bundledDependencies").is_none());
        pkg.normalize().unwrap();
        assert_eq!(pkg.content["bundleDependencies"], expected);
    }
    let explicit = json!(["z", "10", "2", "10"]);
    let data = normalize(json!({"bundleDependencies":explicit}));
    assert_eq!(data["bundleDependencies"], explicit);
}
