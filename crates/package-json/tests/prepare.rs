//! Dynamic test/prepare.js fixtures from @npmcli/package-json v8.0.0.
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};
use std::{fs, path::Path};

fn write(root: &Path, file: &str, value: &str) {
    let path = root.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, value).unwrap();
}
fn prepare(root: &Path, input: Value) -> Value {
    write(root, "package.json", &input.to_string());
    PackageJson::prepare(root).unwrap().content
}

// npm/package-json v8.0.0 test/prepare.js "gypfile", "authors", "readme"
// and "bin", combined to check asyncSteps before syncSteps in lib/normalize.js.
#[test]
fn preparation_changes_follow_step_execution_order() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = json!({"name":"demo","version":"1.2.3","bin":"tool","man":[true,null,{}]});
    write(root, "package.json", &pkg.to_string());
    write(root, "README.md", "body");
    write(root, "AUTHORS", "test");
    write(root, "binding.gyp", "{}");
    let steps = ["_id", "bin", "gypfile", "authors", "readme", "mans"];
    let mut changes = Vec::new();
    let result = PackageJson::prepare_with_changes(
        root,
        root,
        Some(&steps),
        Some(&mut changes),
        |_, msg| panic!("{msg}"),
    )
    .unwrap();
    let expected = [
        r#""scripts.install" was set to "node-gyp rebuild""#,
        r#""gypfile" was set to "true""#,
        r#""contributors" was auto-populated with the contents of the "AUTHORS" file"#,
        r#""readme" was set to the contents of README.md"#,
        r#""readmeFilename" was set to README.md"#,
        r#"removed invalid "man [true]""#,
        r#"removed invalid "man [null]""#,
        r#"removed invalid "man [[object Object]]""#,
        r#"empty "man" was removed"#,
        r#""bin" was converted to an object"#,
        r#""_id" was set to demo@1.2.3"#,
    ];
    assert_eq!(changes, expected);
    assert!(result.content.get("man").is_none());
    assert_eq!(result.content["bin"], json!({"demo":"tool"}));
    let plain = PackageJson::prepare_with_steps(root, root, Some(&steps), |_, _| {}).unwrap();
    assert_eq!(result.content, plain.content);
}

// npm/package-json v8.0.0 lib/normalize.js gypfile and scriptpath steps.
#[test]
fn gyp_inference_preserves_array_script_positions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "binding.gyp", "{}");
    let mut input = json!({"name":"test","version":"1.0.0","scripts":null});
    let result = prepare(root, input.clone());
    assert_eq!(result["scripts"], json!({"install":"node-gyp rebuild"}));
    input["scripts"] = json!(["./node_modules/.bin/run", 0, "test", null]);
    let result = prepare(root, input);
    assert_eq!(result["scripts"], json!(["run", null, "test", null]));
    assert_eq!(result["gypfile"], true);
}

// npm/package-json v8.0.0 test/prepare.js gypfile and normalize.js
// asyncSteps. No command is run while inferring the default script.
#[test]
fn gyp_inference_checks_raw_hooks_before_script_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "binding.gyp", "{}");
    let run = |scripts: Value, steps: &[&str]| {
        let pkg = json!({"scripts":scripts});
        write(root, "package.json", &pkg.to_string());
        PackageJson::prepare_with_steps(root, root, Some(steps), |_, _| {})
            .unwrap()
            .content
    };
    for scripts in [Value::Null, json!(""), json!(false), json!(0)] {
        let pkg = run(scripts, &["gypfile"]);
        assert_eq!(pkg["scripts"], json!({"install":"node-gyp rebuild"}));
        assert_eq!(pkg["gypfile"], true);
    }
    for scripts in [json!("nonempty"), json!(1), json!(true)] {
        let pkg = run(scripts.clone(), &["gypfile"]);
        assert_eq!(pkg["scripts"], scripts);
        assert_eq!(pkg["gypfile"], true);
        let cleaned = run(scripts, &["gypfile", "scripts"]);
        assert!(cleaned.get("scripts").is_none());
        assert_eq!(cleaned["gypfile"], true);
    }
    for scripts in [json!({"install":1}), json!({"preinstall":{}})] {
        let pkg = run(scripts, &["gypfile", "scripts"]);
        assert_eq!(pkg["scripts"], json!({}));
        assert!(pkg.get("gypfile").is_none());
    }
}

#[test]
fn errors_and_internal_fields() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (input, error) in [
        (json!({"version":"not semver"}), "Invalid version"),
        (
            json!({"main":["this is not a thing"]}),
            "must be of type string",
        ),
    ] {
        write(root, "package.json", &input.to_string());
        assert!(PackageJson::prepare(root).unwrap_err().contains(error));
    }
    let value = prepare(
        root,
        json!({"name":"underscore","version":"1.2.3","_lodash":true}),
    );
    assert!(value.get("_lodash").is_none());
    assert_eq!(value["_id"], "underscore@1.2.3");
}
// npm/package-json v8.0.0 test/prepare.js "directories.bin no prefix".
// asyncSteps uses path.basename for the key, but secureAndUnixifyPath
// on each discovered target, including literal Unix filename characters.
#[cfg(unix)]
#[test]
fn bin_directory_preserves_normalized_trailing_separators() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "bin/tool:", "");
    write(root, "bin/group/helper\\", "");
    let data = prepare(root, json!({"name":"demo","directories":{"bin":"bin"}}));
    assert_eq!(data["bin"]["tool:"], "bin/tool/");
    assert_eq!(data["bin"]["helper\\"], "bin/group/helper/");
}

// npm/package-json v8.0.0 test/prepare.js "directories.bin no prefix",
// extended to repeated basenames across multiple levels of glob("**").
#[test]
fn bin_directory_nested_targets_replace_parent_entries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for file in [
        "ztool",
        "a/ztool",
        "z",
        "nested/z",
        "nested/deeper/z",
        "a/.hidden",
        ".dot",
    ] {
        write(root, &format!("bin/{file}"), "");
    }
    let data = prepare(root, json!({"name":"demo","directories":{"bin":"bin"}}));
    let bins = data["bin"].as_object().unwrap();
    assert_eq!(bins["ztool"], "bin/a/ztool");
    assert_eq!(bins["z"], "bin/nested/deeper/z");
    assert_eq!(bins["nested"], "bin/nested");
    assert_eq!(bins["deeper"], "bin/nested/deeper");
    let keys: Vec<_> = bins.keys().map(String::as_str).collect();
    assert_eq!(keys, ["ztool", "z", "nested", "a", "deeper"]);
}

// npm/package-json v8.0.0 test/prepare.js "directories.bin no prefix",
// extended to the JavaScript array-index boundary for command names.
#[test]
fn bin_directory_enumerates_index_keys_before_named_commands() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for file in ["10", "2", "01", "z", "a", "4294967295", "4294967294"] {
        write(root, &format!("bin/{file}"), "");
    }
    let data = prepare(root, json!({"name":"demo","directories":{"bin":"bin"}}));
    let bins = data["bin"].as_object().unwrap();
    let keys: Vec<_> = bins.keys().map(String::as_str).collect();
    let expected = ["2", "10", "4294967294", "z", "a", "4294967295", "01"];
    assert_eq!(keys, expected);
}

#[test]
fn bin() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "bin/echo", "metadata only");
    for input in [json!({"key":{},"n":123}), json!({})] {
        assert!(prepare(root, json!({"bin":input})).get("bin").is_none());
    }
    for input in ["./bin/echo", "../../../../../bin/echo"] {
        assert_eq!(
            prepare(root, json!({"name":"bin-test","bin":input}))["bin"],
            json!({"bin-test":"bin/echo"})
        );
    }
    for prefix in ["./bin", "../../../../../bin"] {
        assert_eq!(
            prepare(root, json!({"directories":{"bin":prefix}}))["bin"],
            json!({"echo":"bin/echo"})
        );
    }
    write(root, "bin/echo2", "not an explicit binary");
    for (input, target) in [
        (r"..\..\..\bin\echo", "bin/echo"),
        (r"..\..\..\.bin\echo", ".bin/echo"),
        ("./bin/echo", "bin/echo"),
        ("./.bin/echo", ".bin/echo"),
    ] {
        assert_eq!(
            prepare(
                root,
                json!({"directories":{"bin":target.split('/').next()},"bin":{"echo":input}})
            )["bin"],
            json!({"echo":target})
        );
    }
    write(
        root,
        "package.json",
        r#"{"name":"bin-test","bin":"./bin/missing"}"#,
    );
    let mut warnings = vec![];
    let pkg = PackageJson::prepare_in(root, root, &mut warnings).unwrap();
    assert_eq!(pkg.content["bin"], json!({"bin-test":"bin/missing"}));
    assert_eq!(warnings, ["No bin file found at bin/missing"]);
    let mut logs = Vec::new();
    let pkg = PackageJson::prepare_with_log(root, root, |id, message| {
        logs.push((id.to_owned(), message));
    })
    .unwrap();
    assert_eq!(pkg.content["bin"], json!({"bin-test":"bin/missing"}));
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].0, "bin-test@");
    assert_eq!(logs[0].1, "No bin file found at bin/missing");
}
// npm/package-json v8.0.0 test/prepare.js "missing" and lib/index.js
// fixSteps. Both file-backed entry points run binRefs before fixName.
#[test]
fn loaded_fix_and_selected_steps_share_bin_reference_warnings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let input = json!({
        "name":"fs", "version":"1.0.0",
        "bin":{"ok":"./bin/echo","cmd":"./bin/missing"}
    });
    write(root, "package.json", &input.to_string());
    write(root, "bin/echo", "");
    for fix in [false, true] {
        let mut pkg = PackageJson::load(root).unwrap();
        let mut messages = Vec::new();
        let log = |id: &str, line: String| {
            assert_eq!(id, "fs@1.0.0");
            messages.push(line);
        };
        if fix {
            pkg.fix_with_warnings(false, false, None, log).unwrap();
        } else {
            let steps = ["fixName", "binRefs"];
            pkg.normalize_steps_with_warnings(&steps, None, log)
                .unwrap();
        }
        assert_eq!(pkg.content["bin"]["cmd"], "bin/missing");
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0], "No bin file found at bin/missing");
        assert!(messages[1].contains("built-in module name"));
    }
}

#[test]
fn man() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "man/man1/test.1", "test");
    write(root, "man/skipped.txt", "test");
    write(root, ".man/man1/test.1", "test");
    for path in ["./man", "../../../../../man", r"..\..\man", "./.man"] {
        let value = prepare(root, json!({"directories":{"man":path}}));
        let page = if path == "./.man" {
            ".man/man1/test.1"
        } else {
            "man/man1/test.1"
        };
        assert_eq!(value["man"], json!([page]));
    }
    for invalid in [json!(123), json!([])] {
        assert!(prepare(root, json!({"man":invalid})).get("man").is_none());
    }
    assert_eq!(
        prepare(root, json!({"man":"./man/test.1"}))["man"],
        json!(["man/test.1"])
    );
    assert_eq!(
        prepare(
            root,
            json!({"directories":{"man":"./man"},"man":"../../test.2"})
        )["man"],
        json!(["test.2"])
    );
}

// npm/package-json v8.0.0 lib/normalize.js expands directories through
// secureAndUnixifyPath only for a truthy field with no explicit declaration.
#[test]
fn directory_expansion_requires_a_string_only_when_selected() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (key, step) in [("man", "mans"), ("bin", "binDir")] {
        for value in [json!(true), json!(1.2), json!([]), json!({})] {
            let mut input = json!({"directories":{(key):value}});
            let run = || PackageJson::prepare_with_steps(root, root, Some(&[step]), |_, _| {});
            write(root, "package.json", &input.to_string());
            let error = run().unwrap_err();
            assert_eq!(error, "ref.replace is not a function");

            input[key] = json!([]);
            write(root, "package.json", &input.to_string());
            assert!(run().unwrap().content.get(key).is_none());
        }
        for value in [Value::Null, json!(false), json!(0), json!("")] {
            let input = json!({"directories":{(key):value}});
            assert!(prepare(root, input).get(key).is_none());
        }
    }
}

// npm/package-json v8.0.0 lib/normalize.js mans uses glob **/*.[0-9].
#[test]
fn directory_manuals_list_parent_matches_before_nested_pages() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for page in ["a/b/help.1", "a/help.1", "help.1", "z.8", ".hidden.1"] {
        write(root, &format!("man/{page}"), "manual");
    }
    let data = prepare(root, json!({"directories":{"man":"man"}}));
    let pages = ["man/z.8", "man/help.1", "man/a/help.1", "man/a/b/help.1"];
    assert_eq!(data["man"], json!(pages));
    let declared = ["man/a/help.1", "man/z.8", "man/help.1"];
    let data = prepare(root, json!({"directories":{"man":"man"},"man":declared}));
    assert_eq!(data["man"], json!(declared));
}

// npm/package-json v8.0.0 lib/normalize.js mans uses glob without nodir.
#[test]
fn manual_glob_includes_matching_directories_but_not_the_search_root() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "docs.1/help.2/topic.3", "manual");
    let data = prepare(root, json!({"directories":{"man":"docs.1"}}));
    let expected = ["docs.1/help.2", "docs.1/help.2/topic.3"];
    assert_eq!(data["man"], json!(expected));
}

// npm/package-json v8.0.0 normalizePackageMan applies secureAndUnixifyPath
// to each glob result, even when a separator was a literal filename byte.
#[cfg(unix)]
#[test]
fn manual_glob_normalizes_separators_after_ordering() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for page in ["nested/topic.1", "z:doc.2", r"a\doc.3", "b:..:help.4"] {
        write(root, &format!("man/{page}"), "manual");
    }
    let data = prepare(root, json!({"directories":{"man":"man"}}));
    let expected = [
        "man/z/doc.2",
        "man/help.4",
        "man/a/doc.3",
        "man/nested/topic.1",
    ];
    assert_eq!(data["man"], json!(expected));
}

// npm/package-json v8.0.0 test/prepare.js "directories.man with man",
// extended to path.join's trailing separator and empty string behavior.
#[test]
fn explicit_man_pages_keep_normalized_string_entries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let input = json!({"man":["./man/","a:","b\\","/",".","","foo.1",null,{}]});
    let result = prepare(root, input);
    assert_eq!(
        result["man"],
        json!(["man/", "a/", "b/", "", "", "", "foo.1"])
    );
    assert_eq!(prepare(root, json!({"man":"/"}))["man"], json!([""]));
    assert!(prepare(root, json!({"man":""})).get("man").is_none());
}

// npm/package-json v8.0.0 lib/normalize.js mans uses the package cwd
// for a literal "." and does not glob when the directory option is empty.
#[test]
fn manual_pages_can_be_discovered_from_the_current_directory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "manual/demo.1", "page");
    write(root, ".hidden/skip.1", "hidden");
    write(root, "demo.11", "wrong suffix");
    for path in [".", "./", "././"] {
        let result = prepare(root, json!({"directories":{"man":path}}));
        assert_eq!(result["man"], json!(["manual/demo.1"]));
    }
    let result = prepare(root, json!({"directories":{"man":""}}));
    assert!(result.get("man").is_none());
}

#[test]
fn bundles_and_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert_eq!(
        prepare(
            root,
            json!({"bundleDependencies":true,"dependencies":{"a":"*"}})
        )["bundleDependencies"],
        json!(["a"])
    );
    for invalid in [json!(null), json!(false)] {
        assert!(
            prepare(root, json!({"bundleDependencies":invalid}))
                .get("bundleDependencies")
                .is_none()
        );
    }
    let value = prepare(root, json!({"bundledDependencies":["a","b","c"]}));
    assert_eq!(value["bundleDependencies"], json!(["a", "b", "c"]));
    assert!(value.get("bundledDependencies").is_none());
    for invalid in [json!(null), json!("1.0.0"), json!({}), json!(["foo"])] {
        assert!(
            prepare(root, json!({"overrides":invalid}))
                .get("overrides")
                .is_none()
        );
    }
    assert_eq!(
        prepare(root, json!({"overrides":{"foo":"1.0.0"}}))["overrides"],
        json!({"foo":"1.0.0"})
    );
}

// npm/package-json v8.0.0 test/prepare.js:306-346 and lib/normalize.js
// syncSteps. The canonical key wins before false is converted or removed.
#[test]
fn bundle_false_is_handled_after_resolving_the_legacy_key() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for input in [
        json!({"bundledDependencies":false}),
        json!({"bundleDependencies":false,"bundledDependencies":["ignored"]}),
    ] {
        let data = prepare(root, input);
        assert!(data.get("bundledDependencies").is_none());
        assert!(data.get("bundleDependencies").is_none());

        let mut pkg = PackageJson::load(root).unwrap();
        pkg.normalize().unwrap();
        assert_eq!(pkg.content["bundleDependencies"], json!([]));
    }

    let mut pkg = PackageJson::load(root).unwrap();
    let mut changes = Vec::new();
    let modifier = "bundleDependenciesDeleteFalse";
    let steps = [modifier];
    let selected =
        PackageJson::prepare_with_steps(root, root, Some(&steps), |_, _| unreachable!()).unwrap();
    assert_eq!(selected.content, pkg.content);
    pkg.normalize_steps(&[modifier], Some(&mut changes))
        .unwrap();
    assert_eq!(pkg.content["bundleDependencies"], false);
    assert!(changes.is_empty());
    pkg.normalize_steps(&["bundleDependencies", modifier], Some(&mut changes))
        .unwrap();
    assert!(pkg.content.get("bundleDependencies").is_none());
    assert_eq!(changes, [r#""bundleDependencies" was removed"#]);
}

#[test]
fn gyp_and_authors() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "build.gyp", "");
    write(root, "AUTHORS", "# ignored\nname from authors file\n");
    for hook in ["install", "preinstall"] {
        let value = prepare(
            root,
            json!({"scripts":{hook:"existing script"},"contributors":"exists"}),
        );
        assert_eq!(value["scripts"], json!({hook:"existing script"}));
        assert_eq!(value["contributors"], "exists");
    }
    let value = prepare(root, json!({}));
    assert_eq!(
        value["contributors"],
        json!([{"name":"name from authors file"}])
    );
    assert_eq!(value["scripts"], json!({"install":"node-gyp rebuild"}));
    assert_eq!(value["gypfile"], true);
}

#[test]
fn readme() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for directory in [false, true] {
        if directory {
            fs::create_dir(root.join("README.md")).unwrap();
        }
        let value = prepare(root, json!({}));
        assert!(value["readme"].as_str().unwrap().contains("No README"));
    }
    fs::remove_dir(root.join("README.md")).unwrap();
    write(root, "README.txt", "txt file");
    write(root, "README", "no extension");
    assert_eq!(prepare(root, json!({}))["readme"], "no extension");
    write(root, "README.md", "readme file");
    assert_eq!(prepare(root, json!({}))["readme"], "readme file");
    assert_eq!(
        prepare(root, json!({"readme":"existing"}))["readme"],
        "existing"
    );
}

// npm/package-json v8.0.0 test/prepare.js "HEAD with valid packed ref"
// and "HEAD with unparseable packed ref" after trimming a loose ref.
#[test]
fn empty_loose_refs_fall_back_to_lowercase_packed_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, ".git/HEAD", "ref: refs/heads/main\n");
    let lower = "a".repeat(40);
    let upper = "A".repeat(40);
    for loose in ["", "  \n", "ref:  \n"] {
        write(root, ".git/refs/heads/main", loose);
        let packed = format!("{upper} refs/heads/main\n{lower} refs/heads/main\n");
        write(root, ".git/packed-refs", &packed);
        assert_eq!(prepare(root, json!({}))["gitHead"], lower);
        write(
            root,
            ".git/packed-refs",
            &format!("{upper} refs/heads/main"),
        );
        assert!(prepare(root, json!({})).get("gitHead").is_none());
    }
    write(root, ".git/refs/heads/main", "abc\n");
    assert_eq!(prepare(root, json!({}))["gitHead"], "abc");
}

// npm/package-json v8.0.0 test/prepare.js "HEAD with no ref",
// "HEAD with valid packed ref" and "HEAD with unparseable packed ref".
#[test]
fn git_head_trims_each_field_after_parsing_the_record() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, ".git/HEAD", "\u{feff}abc\u{feff}");
    assert_eq!(prepare(root, json!({}))["gitHead"], "abc");

    let sha = "a".repeat(40);
    write(root, ".git/HEAD", "ref:   testgitref\n");
    let packed = format!("{sha} \u{feff}testgitref\u{feff}\n");
    write(root, ".git/packed-refs", &packed);
    assert_eq!(prepare(root, json!({}))["gitHead"], sha);
    for ending in ['\r', '\u{2028}', '\u{2029}'] {
        let packed = format!("{sha} testgitref{ending}\n");
        write(root, ".git/packed-refs", &packed);
        assert!(prepare(root, json!({})).get("gitHead").is_none());
    }
}

#[test]
fn git_head() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, ".git/HEAD", "testgitref");
    assert_eq!(prepare(root, json!({}))["gitHead"], "testgitref");
    write(root, ".git/HEAD", "ref: testgitref");
    for bad in ["", "not sure what this is"] {
        write(root, ".git/packed-refs", bad);
        assert!(prepare(root, json!({})).get("gitHead").is_none());
    }
    let sha = "a".repeat(40);
    write(root, ".git/packed-refs", &format!("{sha} testgitref"));
    assert_eq!(prepare(root, json!({}))["gitHead"], sha);
    write(root, ".git/testgitref", "filegitref");
    assert_eq!(prepare(root, json!({}))["gitHead"], "filegitref");
    let sub = root.join("child");
    write(&sub, "package.json", "{}");
    assert_eq!(
        PackageJson::prepare_in(&sub, root, &mut vec![])
            .unwrap()
            .content["gitHead"],
        "filegitref"
    );
    assert!(
        PackageJson::prepare(&sub)
            .unwrap()
            .content
            .get("gitHead")
            .is_none()
    );
    write(root, ".git/HEAD", "ref: ../package.json");
    assert!(prepare(root, json!({})).get("gitHead").is_none());
}

// npm/package-json v8.0.0 test/prepare.js types and lib/normalize.js
// fillTypes. The cancelled directories do not have to exist.
#[test]
fn declaration_lookup_normalizes_only_local_dot_segments() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("pkg");
    write(&root, "index.d.ts", "");
    write(&root, "lib/doc.d.ts", "");
    write(dir.path(), "index.d.ts", "");
    for (main, expected) in [
        ("missing/../index.js", "./index.d.ts"),
        ("a/b/../../index.js", "./index.d.ts"),
        ("lib/missing/../doc.mjs", "./lib/doc.d.ts"),
        ("lib/../lib/doc.js", "./lib/doc.d.ts"),
        ("./lib/a/../doc", "./lib/doc.d.ts"),
    ] {
        let pkg = prepare(&root, json!({"main":main}));
        assert_eq!(pkg["types"], expected);
    }
    for main in ["../index.js", "missing/../../index.js"] {
        assert!(prepare(&root, json!({"main":main})).get("types").is_none());
    }
}

// npm/package-json v8.0.0 test/prepare.js types and lib/normalize.js fillTypes.
#[test]
fn declaration_lookup_uses_the_extension_before_joining_the_basename() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for file in [
        "..d.ts",
        "dir.name.d.ts",
        "dir.d.ts",
        "name.js.d.ts",
        "name.d.ts",
    ] {
        write(root, file, "");
    }
    for (main, expected) in [
        (".", "./..d.ts"),
        ("./", "./..d.ts"),
        ("sub/..", "./..d.ts"),
        ("dir.name/.", "./dir.name.d.ts"),
        ("dir.name/child/..", "./dir.name.d.ts"),
        ("dir.name/..js", "./dir.name.d.ts"),
        ("dir.name/child/...js", "./dir.name.d.ts"),
        ("sub/...js", "./..d.ts"),
        ("dir.name", "./dir.d.ts"),
        ("name.js/.", "./name.js.d.ts"),
        ("name.js/", "./name.d.ts"),
    ] {
        let pkg = prepare(root, json!({"main":main}));
        assert_eq!(pkg["types"], expected, "{main}");
    }
}

#[test]
fn types() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let empty = prepare(root, json!({}));
    assert!(empty.get("type").is_none());
    assert!(empty.get("types").is_none());
    write(root, "index.d.ts", "");
    assert_eq!(prepare(root, json!({}))["types"], "./index.d.ts");
    for base in ["custom-path", "lib/custom-path", "a/b/c"] {
        write(root, &format!("{base}.d.ts"), "");
        assert_eq!(
            prepare(root, json!({"main":format!("./{base}.js")}))["types"],
            format!("./{base}.d.ts")
        );
    }
    assert_eq!(
        prepare(root, json!({"types":"@types/express"}))["types"],
        "@types/express"
    );
}

// npm/package-json v8.0.0 test/prepare.js "types" and lib/normalize.js
// fillTypes keep POSIX filename characters in the declared sidecar.
#[cfg(unix)]
#[test]
fn types_preserve_literal_colons_and_backslashes_in_unix_filenames() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for stem in ["lib:main", r"lib\main"] {
        let main = format!("{stem}.js");
        let filename = format!("{stem}.d.ts");
        write(root, &filename, "");
        let content = prepare(root, json!({"main":main}));
        assert_eq!(content["types"], format!("./{filename}"));
    }
}

// The native assertions run without npm. In the differential job use
// npm's bundled package-json and load only our local, synthetic module.
fn compare_declarations(root: &Path, actual: &Value) {
    let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") else {
        return;
    };
    let probe = r#"
        import { createRequire } from 'node:module'
        const require = createRequire(process.argv[1])
        const PackageJson = require('@npmcli/package-json')
        const { content } = await PackageJson.prepare(process.cwd())
        if (content.name === 'prepared-self-reference') {
            const entry = await import('prepared-self-reference')
            if (entry.default !== 'esm') throw new Error('Unexpected export')
            if (typeof content.exports === 'object') {
                const sub = await import('prepared-self-reference/a')
                if (sub.default !== 'sub') throw new Error('Unexpected subpath')
            }
        }
        process.stdout.write(JSON.stringify(content))
    "#;
    let output = std::process::Command::new("node")
        .current_dir(root)
        .env_remove("NODE_OPTIONS")
        .env_remove("NODE_PATH")
        .args(["--input-type=module", "--eval", probe])
        .arg(std::path::absolute(oracle).unwrap())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected: Value = serde_json::from_slice(&output.stdout).unwrap();
    for key in ["type", "exports", "main", "types", "typings"] {
        assert_eq!(actual.get(key), expected.get(key), "{key}");
    }
}

// @npmcli/package-json v8.0.0, test/prepare.js:631 and :648 both skip
// an expectation of "./a/b/c/d.ts". Keep that inference deferred and
// unmapped. Today only package.json supplies metadata, not adjacent JSON.
fn check_export_sidecar(sidecar: &str, manifest: Value, base: &str) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, &format!("{base}.d.ts"), "a file that exists");
    write(root, &format!("{base}.js"), "another file that exists");
    let baseline = prepare(root, json!({}));
    write(root, sidecar, &manifest.to_string());
    let plain = PackageJson::prepare(root).unwrap().content;
    assert_eq!(plain, baseline);
    compare_declarations(root, &plain);
    for field in ["type", "types", "exports"] {
        assert!(plain.get(field).is_none(), "{field}");
    }

    // Moving exports into package.json preserves the field, but only
    // main (default index.js) is probed for declarations.
    let esm = prepare(root, manifest.clone());
    assert_eq!(esm["exports"], manifest["exports"]);
    assert!(esm.get("types").is_none());
    write(root, "index.d.ts", "export {}");
    let mut input = manifest;
    assert_eq!(prepare(root, input.clone())["types"], "./index.d.ts");
    input["typings"] = "./provided.d.ts".into();
    let declared = prepare(root, input);
    assert_eq!(declared["typings"], "./provided.d.ts");
    assert!(declared.get("types").is_none());
    compare_declarations(root, &declared);

    // A working self-reference can use exports at runtime even though
    // the declaration probe still checks main and defaults to index.js.
    fs::remove_file(root.join("index.d.ts")).unwrap();
    write(root, &format!("{base}.js"), "export default 'esm'");
    write(
        root,
        &format!("{base}.d.ts"),
        "declare const entry: 'esm'; export default entry;",
    );
    write(root, "a.mjs", "export default 'sub'");
    let mut module = json!({
        "name": "prepared-self-reference",
        "version": "1.0.0",
        "type": "module",
        "exports": esm["exports"],
    });
    let embedded = prepare(root, module.clone());
    assert_eq!(embedded["type"], "module");
    assert_eq!(embedded["exports"], module["exports"]);
    assert!(embedded.get("types").is_none());
    compare_declarations(root, &embedded);

    write(root, "legacy.cjs", "module.exports = 'legacy'");
    write(root, "legacy.d.ts", "export {}");
    module["main"] = "./legacy.cjs".into();
    let mapped = prepare(root, module.clone());
    assert_eq!(mapped["types"], "./legacy.d.ts");
    compare_declarations(root, &mapped);
    module["types"] = format!("./{base}.d.ts").into();
    let explicit = prepare(root, module.clone());
    assert_eq!(explicit["types"], module["types"]);
    compare_declarations(root, &explicit);
}

#[test]
fn declaration_inference_ignores_esm_exports() {
    check_export_sidecar(
        "exports.json",
        json!({"type":"module","exports":{".":"./a/b/c.js","./a":"./a.mjs"}}),
        "a/b/c",
    );
}

#[test]
fn declaration_inference_ignores_sugared_exports() {
    check_export_sidecar("sugar.json", json!({"exports":"./a/b.js"}), "a/b");
}

#[test]
fn index_comment() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for index in [
        None,
        Some("no comments here"),
        Some("console.log(\"I don't close my comment\")\n/**package\n{\n}"),
    ] {
        if let Some(text) = index {
            write(root, "index.js", text);
        }
        let error = PackageJson::prepare(root).unwrap_err();
        assert!(error.starts_with("ENOENT:"), "{error}");
        assert!(error.contains("package.json"), "{error}");
    }
    write(root, ".git/HEAD", "testgitref");
    write(
        root,
        "index.js",
        r#"throw new Error("must not execute")
/**package
{"name":"from-index","version":"1.0.0","description":"Package that is just an index.js"}
**/"#,
    );
    let mut pkg = PackageJson::prepare(root).unwrap();
    assert_eq!(
        pkg.content,
        json!({"_id":"from-index@1.0.0","name":"from-index","version":"1.0.0","description":"Package that is just an index.js","readme":"ERROR: No README data found!","gitHead":"testgitref"})
    );
    assert!(
        pkg.save()
            .unwrap_err()
            .to_string()
            .contains("No package.json")
    );
}

// npm/package-json v8.0.0 test/prepare.js, "parseable index.js" and
// "index.js present but invalid", with lib/index.js fromComment boundaries.
#[test]
fn index_comments_follow_javascript_line_and_space_rules() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let separated = "x\u{2028}/**package {\"name\":\"four\"} **/\u{2029}x";
    for (text, name) in [
        (r#"/**package * {"name":"one"} **/"#, "one"),
        ("/**package\n * {\"name\":\"two\"} **/", "two"),
        ("/**package\r * {\"name\":\"three\"}\r**/", "three"),
        (separated, "four"),
        ("/**package\n\u{a0}\n * {\"name\":\"six\"} **/", "six"),
        ("/**package\n\u{2028}\n * {\"name\":\"seven\"} **/", "seven"),
        ("/**package\u{feff}{\"name\":\"five\"} **/", "five"),
    ] {
        write(root, "index.js", text);
        let pkg = PackageJson::prepare(root).unwrap();
        assert_eq!(pkg.content["name"], name);
    }
    let description = "one\u{2028}two";
    let record = json!({"name":"seven","description":description});
    write(root, "index.js", &format!("/**package\n * {record}\n**/"));
    let pkg = PackageJson::prepare(root).unwrap();
    assert_eq!(pkg.content["description"], description);
    for text in [
        "/**package\u{85}{\"name\":\"six\"} **/",
        r#"/**package {"name":"eight"} **/ extra"#,
        "/**package\n\u{a0}\n {\"name\":\"nine\"}\n**/",
    ] {
        write(root, "index.js", text);
        let error = PackageJson::prepare(root).unwrap_err();
        assert!(error.starts_with("ENOENT:"), "{error}");
    }
}

// npm/package-json v8.0.0 test/prepare.js "parseable index.js" and
// lib/index.js load(path, true) on a directory read error.
#[test]
fn directory_manifest_can_only_fall_back_to_detached_index_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let canonical = tmp.path().canonicalize().unwrap();
    let root = canonical.as_path();
    let manifest = root.join("package.json");
    fs::create_dir(&manifest).unwrap();
    let text = r#"/**package {"name":"from-index","version":"1.0.0"} **/"#;
    write(root, "index.js", text);
    let error = PackageJson::load(root).unwrap_err();
    let fixed = PackageJson::load_for_fix(root).unwrap();
    let prepared = PackageJson::prepare(root).unwrap();
    assert_eq!(prepared.content["_id"], "from-index@1.0.0");
    for mut pkg in [fixed, prepared] {
        assert_eq!(pkg.content["name"], "from-index");
        let reason = pkg.save().unwrap_err().to_string();
        assert_eq!(reason, "No package.json to save to");
    }
    assert!(manifest.is_dir());
    write(root, "index.js", "not metadata");
    assert_eq!(PackageJson::load_for_fix(root).unwrap_err(), error);
    assert_eq!(PackageJson::prepare(root).unwrap_err(), error);
}

#[test]
fn single_line_metadata_and_invalid_head() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "index.js", r#"/**package {"name":"one-line"} **/"#);
    write(root, ".git/HEAD", "ref: config");
    write(root, ".git/config", "synthetic");
    let pkg = PackageJson::prepare(root).unwrap();
    assert_eq!(pkg.content["name"], "one-line");
    assert!(pkg.content.get("gitHead").is_none());
    write(root, ".git/HEAD", "ref: refs/heads/branch");
    write(root, ".git/refs/heads/branch", "unexpected\ncontent");
    assert!(
        PackageJson::prepare(root)
            .unwrap()
            .content
            .get("gitHead")
            .is_none()
    );
}

#[cfg(unix)]
#[test]
fn refuses_symlinked_metadata() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("pkg");
    fs::create_dir(&root).unwrap();
    write(dir.path(), "elsewhere", "not in package");
    for target in ["AUTHORS", "README.md", "index.d.ts"] {
        symlink(dir.path().join("elsewhere"), root.join(target)).unwrap();
    }
    let value = prepare(&root, json!({}));
    assert_eq!(value["readme"], "ERROR: No README data found!");
    assert!(value.get("contributors").is_none());
    assert!(value.get("types").is_none());
}

// npm/package-json v8.0.0 test/prepare.js bin "missing" and "good"
// with the bin and binRefs steps selected separately.
#[test]
fn bin_refs_normalize_declared_targets_without_scanning_directories() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = json!({"name":"bin-test","bin":"./bin/missing"});
    write(root, "package.json", &pkg.to_string());
    for step in ["bin", "binRefs"] {
        let mut warnings = Vec::new();
        let result = PackageJson::prepare_with_steps(root, root, Some(&[step]), |id, message| {
            assert_eq!(id, "bin-test@");
            warnings.push(message);
        })
        .unwrap();
        assert_eq!(result.content["bin"], json!({"bin-test":"bin/missing"}));
        if step == "binRefs" {
            assert_eq!(warnings, ["No bin file found at bin/missing"]);
        } else {
            assert!(warnings.is_empty());
        }
    }
    write(root, "bin/echo", "");
    write(root, "package.json", r#"{"directories":{"bin":"bin"}}"#);
    let steps = ["bin", "binRefs"];
    let result = PackageJson::prepare_with_steps(root, root, Some(&steps), |_, msg| {
        panic!("{msg}");
    })
    .unwrap();
    assert!(result.content.get("bin").is_none());
}

// npm/package-json v8.0.0 test/prepare.js "directories.man with man"
// and lib/normalize.js gitHead use JavaScript truthiness for fallback.
#[test]
fn falsy_fields_allow_directory_and_head_inference() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "man/doc.1", "");
    write(root, ".git/HEAD", "testgitref");
    let steps = ["mans", "gitHead"];
    for value in [Value::Null, json!(false), json!(""), json!(0), json!([])] {
        let pkg = json!({"directories":{"man":"man"},"man":value,"gitHead":value});
        write(root, "package.json", &pkg.to_string());
        let result = PackageJson::prepare_with_steps(root, root, Some(&steps), |_, _| {}).unwrap();
        if value.is_array() {
            assert!(result.content.get("man").is_none());
            assert_eq!(result.content["gitHead"], value);
        } else {
            assert_eq!(result.content["man"], json!(["man/doc.1"]));
            assert_eq!(result.content["gitHead"], "testgitref");
        }
    }
}

// npm/package-json v8.0.0 test/prepare.js "authors", extended to the
// difference between the AUTHORS line splitter and the JS comment matcher.
#[test]
fn author_comment_matching_respects_javascript_line_terminators() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let lines = [
        "  # heading\r\nAlice",
        "\u{2028}# heading",
        " # heading\u{2028}Alice",
        " # heading\u{2029}Bob",
        "# heading\rCarol",
        "# trailing\r",
        " # heading\u{85}D",
        "\u{feff}# heading",
        "Dave",
    ];
    write(root, "AUTHORS", &lines.join("\n"));
    write(root, "package.json", "{}");
    let steps = ["authors"];
    let pkg = PackageJson::prepare_with_steps(root, root, Some(&steps), |_, _| {}).unwrap();
    let expected = [
        "Alice",
        "# heading\u{2028}Alice",
        "# heading\u{2029}Bob",
        "# heading\rCarol",
        "Dave",
    ];
    assert_eq!(pkg.content["contributors"], json!(expected));
}

// npm/package-json v8.0.0 test/prepare.js "authors" and "readme".
// Select these steps alone to inspect contributor lines before people parsing.
#[test]
fn documentation_uses_node_utf8_and_author_whitespace() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "package.json", "{}");
    let authors = "\u{feff}# heading\r\n \u{feff}Alice\u{feff}\r\n\u{85}Bob\u{85}\n";
    let mut bytes = authors.as_bytes().to_vec();
    bytes.extend_from_slice(b"A\xffB");
    fs::write(root.join("AUTHORS"), bytes).unwrap();
    fs::write(root.join("README.md"), b"A\xffB").unwrap();
    let steps = ["authors", "readme"];
    let result = PackageJson::prepare_with_steps(root, root, Some(&steps), |_, _| {}).unwrap();
    assert_eq!(
        result.content["contributors"],
        json!(["Alice", "\u{85}Bob\u{85}", "A\u{fffd}B"])
    );
    assert_eq!(result.content["readme"], "A\u{fffd}B");
    assert_eq!(result.content["readmeFilename"], "README.md");
}

#[test]
fn skipping_steps() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = json!({
        "scripts":{"test":"./node_modules/.bin/test"},
        "main":"./custom-path.js",
        "bin":{"foo":["invalid"],"bar":"./nonexistent"},
        "directories":{"man":"./man","bin":"./bin"}
    });
    write(root, "package.json", &pkg.to_string());
    for file in [
        "build.gyp",
        "server.js",
        "AUTHORS",
        "man/man1/test.1",
        "bin/echo",
        ".git/HEAD",
        "custom-path.d.ts",
    ] {
        write(root, file, "fixture");
    }
    let run = |steps: &[&str]| {
        PackageJson::prepare_with_steps(root, root, Some(steps), |_, msg| panic!("{msg}"))
            .unwrap()
            .content
    };
    assert_eq!(run(&[]), pkg);
    let mut expected = pkg;
    expected["types"] = "./custom-path.d.ts".into();
    assert_eq!(run(&["fillTypes"]), expected);
}

// npm/package-json v8.0.0 lib/normalize.js syncSteps, extending
// test/prepare.js's explicit step selection to the field fixes.
#[test]
fn individual_fixes_leave_unselected_fields_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let initial = json!({
        "name":" test ", "version":"v1.2.3", "repository":"npm/cli",
        "dependencies":["npm@1.0.0"], "scripts":{"test":false}
    });
    write(root, "package.json", &initial.to_string());
    for (step, field, value) in [
        ("fixName", "name", json!("test")),
        ("fixNameField", "name", json!("test")),
        ("fixVersionField", "version", json!("1.2.3")),
        (
            "fixRepositoryField",
            "repository",
            json!({"type":"git","url":"git+https://github.com/npm/cli.git"}),
        ),
        ("fixDependencies", "dependencies", json!({"npm":"1.0.0"})),
    ] {
        let mut expected = initial.clone();
        expected[field] = value;
        let steps = [step];
        let no_warn = |_: &str, _: String| unreachable!();
        let result = PackageJson::prepare_with_steps(root, root, Some(&steps), no_warn);
        assert_eq!(result.unwrap().content, expected, "{step}");
    }

    let mut pkg = PackageJson::load(root).unwrap();
    let mut changes = Vec::new();
    let steps = ["_id", "fixVersionField", "fixNameField"];
    pkg.normalize_steps(&steps, Some(&mut changes)).unwrap();
    assert_eq!(pkg.content["_id"], " test @v1.2.3");
    assert_eq!(
        changes,
        [
            r#"Whitespace was trimmed from "name""#,
            r#""version" was cleaned and set to "1.2.3""#,
            r#""_id" was set to  test @v1.2.3"#,
        ]
    );
    pkg.content["name"] = "   ".into();
    pkg.normalize_steps(&["_attributes", "_id", "fixName"], None)
        .unwrap();
    assert!(pkg.content.get("_id").is_none());
}

#[test]
fn filesystem_metadata_precedes_normalize_data() {
    // npm/package-json v8.0.0 lib/normalize.js runs asyncSteps before syncSteps.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let author = "Taylor <taylor@example.org> (https://example.org/)";
    let readme = "# Project\n\nThe first\nparagraph.\n\nDetails.\n";
    write(
        root,
        "AUTHORS",
        &format!("  # comment\r\n {author} \r\n\r\n"),
    );
    write(root, "README.md", readme);
    let data = prepare(root, json!({}));
    assert_eq!(data["description"], "The first paragraph.");
    assert_eq!(data["readme"], readme);
    assert_eq!(data["readmeFilename"], "README.md");
    assert_eq!(
        data["contributors"],
        json!([{"name":"Taylor","email":"taylor@example.org","url":"https://example.org/"}])
    );
    let steps = ["authors", "readme"];
    let selected =
        PackageJson::prepare_with_steps(root, root, Some(&steps), |_, _| unreachable!()).unwrap();
    assert_eq!(
        selected.content,
        json!({"contributors":[author],"readme":readme,"readmeFilename":"README.md"})
    );
    let data = prepare(root, json!({"description":"Explicit","contributors":[]}));
    assert_eq!(data["description"], "Explicit");
    assert_eq!(data["contributors"], json!([]));
}

#[test]
fn readme_step_alone_handles_empty_or_absent_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "package.json", "{}");
    for exists in [false, true] {
        if exists {
            write(root, "README.md", "");
        }
        let steps = ["readme"];
        let data = PackageJson::prepare_with_steps(root, root, Some(&steps), |_, _| unreachable!())
            .unwrap()
            .content;
        assert_eq!(data["readme"], "ERROR: No README data found!");
        assert_eq!(data.get("readmeFilename").is_some(), exists);
        assert!(data.get("description").is_none());
    }
}

// npm/package-json v8.0.0 test/prepare.js README selection, with
// multiple candidates matched by the same glob in lib/normalize.js.
#[test]
fn readme_selection_prefers_the_first_markdown_in_glob_order() {
    for reversed in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut names = ["README", "README.README", "README.markdown", "README.en.md"];
        if reversed {
            names.reverse();
        }
        for name in names {
            write(root, name, name);
        }
        write(root, "README.md", "selected");
        let data = prepare(root, json!({}));
        assert_eq!(data["readmeFilename"], "README.md");
        assert_eq!(data["readme"], "selected");
        for name in ["README.md", "README.markdown", "README.en.md"] {
            fs::remove_file(root.join(name)).unwrap();
        }
        let data = prepare(root, json!({}));
        assert_eq!(data["readmeFilename"], "README");
    }
}

// Extend @npmcli/package-json v8.0.0 test/prepare.js README fixtures with
// the glob and suffix rules in lib/normalize.js.
#[test]
fn readme_suffixes_and_case_sensitive_fallback() {
    for file in ["README.en.md", "readme.MKDN", "README.mkdwn"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "README", "fallback");
        write(root, file, "selected");
        let data = prepare(root, json!({}));
        assert_eq!(data["readmeFilename"], file);
        assert_eq!(data["readme"], "selected");
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for file in ["readme", "README.dm", "READMEextra.md", "README.md.txt"] {
        write(root, file, "ignored");
    }
    let data = prepare(root, json!({}));
    assert_eq!(data["readme"], "ERROR: No README data found!");
    assert!(data.get("readmeFilename").is_none());
}

// Extend @npmcli/package-json ebc5daff test/prepare.js:591,612. The
// fillTypes step uses main || 'index.js', then checks property presence.
#[test]
fn fill_types_distinguishes_falsy_main_from_explicit_declaration_fields() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "index.d.ts", "export {}");
    let run = |input: Value| {
        let steps = ["fillTypes"];
        write(root, "package.json", &input.to_string());
        PackageJson::prepare_with_steps(root, root, Some(&steps), |_, _| unreachable!())
    };
    for main in [json!(0), json!(0.0), json!(false), json!(""), Value::Null] {
        let data = run(json!({"main":main})).unwrap().content;
        assert_eq!(data, json!({"main":main,"types":"./index.d.ts"}));
    }
    for input in [json!({"main":0,"types":null}), json!({"typings":false})] {
        assert_eq!(run(input.clone()).unwrap().content, input);
    }
    for main in [json!(1), json!(-1), json!(true), json!([]), json!({})] {
        let err = run(json!({"main":main})).unwrap_err();
        assert_eq!(err, r#"The "main" attribute must be of type string."#);
    }
}

// npm/package-json v8.0.0 test/prepare.js bin "missing" and "good".
// asyncSteps uses fs.access for both binRefs and fillTypes.
#[test]
fn metadata_access_checks_accept_existing_directories() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("index.d.ts")).unwrap();
    write(root, "bin/nested/tool", "data");
    let pkg = json!({"name":"demo","directories":{"bin":"bin"}});
    write(root, "package.json", &pkg.to_string());
    let steps = ["binDir", "binRefs", "fillTypes"];
    let result =
        PackageJson::prepare_with_steps(root, root, Some(&steps), |_, msg| panic!("{msg}"))
            .unwrap();
    assert_eq!(result.content["types"], "./index.d.ts");
    assert_eq!(result.content["bin"]["nested"], "bin/nested");
    assert_eq!(result.content["bin"]["tool"], "bin/nested/tool");
}

// npm/package-json v8.0.0 lib/normalize.js asyncSteps captures pkgId
// before normalization and reports missing bins in JS enumeration order.
#[test]
fn bin_warnings_use_the_original_package_id_and_numeric_key_order() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (version, id) in [
        (Value::Null, "demo@"),
        (json!(false), "demo@false"),
        (json!(1e-6), "demo@0.000001"),
        (json!(["one", "two"]), "demo@one,two"),
    ] {
        let bin = json!({"z":"missingZ","10":"missing10","2":"missing2"});
        let pkg = json!({"name":"demo","version":version,"bin":bin});
        write(root, "package.json", &pkg.to_string());
        let mut warnings = Vec::new();
        let steps = ["binRefs"];
        PackageJson::prepare_with_steps(root, root, Some(&steps), |label, message| {
            assert_eq!(label, id);
            warnings.push(message);
        })
        .unwrap();
        let expected = ["missing2", "missing10", "missingZ"];
        assert_eq!(
            warnings,
            expected.map(|p| format!("No bin file found at {p}"))
        );
    }
}

// npm/package-json v8.0.0 lib/normalize.js normalize() awaits asyncSteps
// before syncSteps regardless of the order of the requested step names.
#[test]
fn prepare_checks_bins_and_types_before_fixing_name_and_version() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let steps = ["fixName", "fixVersionField", "binRefs", "fillTypes"];
    let mut pkg = json!({"name":" demo ","version":"1.0.0","bin":"./missing"});
    let mut warnings = Vec::new();
    let mut run = |input: &Value| {
        write(root, "package.json", &input.to_string());
        PackageJson::prepare_with_steps(root, root, Some(&steps), |id, message| {
            assert_eq!(message, "No bin file found at missing");
            warnings.push(id.to_owned());
        })
    };
    let data = run(&pkg).unwrap().content;
    assert_eq!(data["name"], "demo");
    assert_eq!(data["bin"], json!({" demo ":"missing"}));
    pkg["version"] = json!("bad");
    assert_eq!(run(&pkg).unwrap_err(), r#"Invalid version: "bad""#);
    pkg["main"] = json!(123);
    let error = run(&pkg).unwrap_err();
    assert_eq!(error, r#"The "main" attribute must be of type string."#);
    assert_eq!(warnings, [" demo @1.0.0", " demo @bad"]);
}
