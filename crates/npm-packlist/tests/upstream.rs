//! npm/npm-packlist v11.3.0 (ISC). Fixtures retain the upstream tree, manifest,
//! ignore rules, assertion order and expected paths. Ordinary file bodies do
//! not affect inclusion and have been replaced by empty strings.
use modpkg_npm_packlist::packlist_report;
use serde_json::Value;
use std::{fs, path::Path};

fn materialize(dir: &Path, files: &Value) {
    fs::create_dir_all(dir).unwrap();
    for (name, body) in files.as_object().unwrap() {
        assert!(!name.contains(['/', '\\', ':']) && !matches!(name.as_str(), "." | ".."));
        let path = dir.join(name);
        if let Some(text) = body.as_str() {
            fs::write(path, text).unwrap();
        } else if let Some(target) = body["$link"].as_str() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(target, path).unwrap();
            #[cfg(not(unix))]
            panic!("unexpected symbolic link: {target}");
        } else {
            materialize(&path, body)
        }
    }
}

// npm/cli 7acc3775 npm-packlist/node_modules/ignore-walk/lib/index.js
// onReadIgnoreFile enables dot and matchBase, including after negation.
#[test]
fn optional_stems_match_a_bare_extension_in_ignore_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}", ".js":"", "index.js":"", "keep.js":"",
            "lib":{".js":"", "index.js":""}
        }),
    );
    let files = |rule: &str| {
        fs::write(root.join(".npmignore"), rule).unwrap();
        modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap()
    };
    for pattern in ["?(index).js", "{,index}.js"] {
        assert_eq!(files(pattern), ["keep.js", "package.json"]);
        let selected = files(&format!("*.js\n!lib/{pattern}"));
        assert_eq!(selected, ["lib/.js", "lib/index.js", "package.json"]);
    }
}

// npm/cli 7acc3775 ignore-walk uses minimatch with matchBase and
// extglob enabled. A leading optional prefix preserves the bare filename.
#[test]
fn ignore_rules_match_optional_prefixes_at_component_boundaries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}", "index.js":"", "test-index.js":"", "other.js":"",
            "lib":{"index.js":"", "test-index.js":"", "other.js":""}
        }),
    );
    let files = |rule: &str| {
        fs::write(root.join(".npmignore"), rule).unwrap();
        modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap()
    };
    for pattern in [
        "?(test-)index.js",
        "{,test-}index.js",
        "?(test-)[ix]ndex.js",
        "{,test-}[ix]ndex.js",
        "?(test-)?ndex.js",
        "{,test-}?ndex.js",
    ] {
        let root_files = files(pattern);
        assert_eq!(root_files, ["lib/other.js", "other.js", "package.json"]);
        let selected = files(&format!("*.js\n!lib/{pattern}"));
        let expected = ["lib/index.js", "lib/test-index.js", "package.json"];
        assert_eq!(selected, expected);
    }
    for pattern in ["?(test-)*.js", "{test-,}*.js"] {
        assert_eq!(files(pattern), ["package.json"]);
        let selected = files(&format!("*.js\n!lib/{pattern}"));
        let expected = [
            "lib/index.js",
            "lib/other.js",
            "lib/test-index.js",
            "package.json",
        ];
        assert_eq!(selected, expected);
    }
}

// npm/cli 7acc3775 npm-packlist/node_modules/ignore-walk/lib/index.js
// passes rules to Minimatch with nocase and extglob enabled.
#[test]
fn ignore_files_allow_extglob_alternation_and_later_negation() {
    for filename in [".npmignore", ".gitignore"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        materialize(
            root,
            &serde_json::json!({
                "package.json":"{}", "demo.js":"", "demo.cjs":"", "keep.js":"",
                "demo.txt":"", "demo.TS":"", "src.js":""
            }),
        );
        fs::write(root.join(filename), "*.@(js|ts)\n!@(keep|src).js\n").unwrap();
        let files = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
        let expected = ["demo.cjs", "keep.js", "src.js", "package.json", "demo.txt"];
        assert_eq!(files, expected);
    }
}

// npm/cli 7acc3775 ignore-walk passes whole lines to minimatch.
// Brace expansion precedes optional groups and later negations.
#[test]
fn ignore_directories_can_mix_ranges_and_extglobs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}",
            "lib1":{"a.js":"", "a.jsx":""},
            "lib2":{"a.ts":"", "b.jsx":""},
            "lib3":{"a.ts":"", "b.css":""}
        }),
    );
    let rules = "lib{1..2}/*.@(js|ts)?(x)\n!lib[12]/@(a|b).jsx\n";
    fs::write(root.join(".npmignore"), rules).unwrap();
    let files = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
    let expected = [
        "lib3/b.css",
        "package.json",
        "lib1/a.jsx",
        "lib2/b.jsx",
        "lib3/a.ts",
    ];
    assert_eq!(files, expected);
}

// npm/npm-packlist v11.3.0 processPackage and npm/cli 7acc3775
// ignore-walk: empty extglob arms match an empty inline suffix.
#[test]
fn empty_extglob_alternatives_survive_files_and_ignore_translation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}", "file.js":"", "file-p.js":"", "file-dev.js":"", "filename.js":""
        }),
    );
    let pkg = serde_json::json!({"files":["file@().js"]});
    let paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    assert_eq!(paths, ["file.js", "package.json"]);
    let patterns = ["file@(-p|).js", "file@(|-p).js", "file?(-p|).js"];
    for pattern in patterns {
        let pkg = serde_json::json!({"files":[pattern]});
        let paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(paths, ["file-p.js", "file.js", "package.json"]);
        fs::write(root.join(".npmignore"), pattern).unwrap();
        let paths = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
        assert_eq!(paths, ["file-dev.js", "filename.js", "package.json"]);
    }
}

// npm/cli 7acc3775 globSync and ignore-walk minimatch both consume
// empty extglobs before a literal component, even after a slash.
#[test]
fn empty_extglob_prefixes_keep_literal_filenames() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}", "abc.js":"", "keep.js":"", "src":{"abc.js":""}
        }),
    );
    for group in ["@()", "?()", "@(|)"] {
        let rule = format!("{group}abc.js");
        let nested = format!("src/{rule}");
        let pkg = serde_json::json!({"files":[rule, nested]});
        let files = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(files, ["abc.js", "src/abc.js", "package.json"]);

        fs::write(root.join(".npmignore"), rule).unwrap();
        let files = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
        assert_eq!(files, ["keep.js", "package.json"]);
    }
}

// npm/cli 7acc3775 ignore-walk onReadIgnoreFile uses minimatch for
// both empty choices in one rule, including a later negation.
#[test]
fn optional_ignore_suffixes_combine_before_the_next_rule() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let variants = ["pkg.js", "pkg.min.js", "pkg.js.map", "pkg.min.js.map"];
    fs::write(root.join("package.json"), "{}").unwrap();
    for name in variants {
        fs::write(root.join(name), "").unwrap();
    }
    let list = |rules: &str| {
        fs::write(root.join(".npmignore"), rules).unwrap();
        modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap()
    };
    for rule in [
        "pkg{,.min}.js{,.map}",
        "pkg{.min,}.js{.map,}",
        "pkg?(.min).js?(.map)",
        "pkg?(.min).js?(.map|.txt)",
    ] {
        assert_eq!(list(rule), ["package.json"]);
        let files = list(&format!("*.js\n*.map\n!{rule}\npkg.min.js.map"));
        assert_eq!(files, ["pkg.js", "pkg.min.js", "package.json", "pkg.js.map"]);
    }
}

// npm/cli 7acc3775 ignore-walk uses minimatch brace expansion,
// including empty alternatives in negative rules.
#[test]
fn optional_brace_suffixes_in_ignores_keep_the_empty_choice() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}", "a.js":"", "a.min.js":"", "a.map.js":"",
            "b.js":"", "b.min.js":"", "sub":{"a.js":""}
        }),
    );
    for rules in [
        "a{,.min,.map}.js",
        "a{.min,.map,}.js",
        "*.js\n!b{,.min}.js",
        "a{,.[m]in,.ma[p]}.js",
        "a{.mi[n],.map,}.js",
        "*.js\n!b{,.[mn]in}.js",
    ] {
        fs::write(root.join(".npmignore"), rules).unwrap();
        let files = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
        assert_eq!(files, ["b.js", "b.min.js", "package.json"], "{rules}");
    }
}

// npm/cli 7acc3775 ignore-walk with minimatch braceExpand followed
// by character class matching in both exclusions and re-inclusions.
#[test]
fn optional_ignore_suffixes_combine_with_classes_and_ranges() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}", "pkg1.js":"", "pkg2.js.map":"",
            "pkg3.js":"", "lib":{"pkg1.js.map":""}
        }),
    );
    let list = |rules: &str| {
        fs::write(root.join(".npmignore"), rules).unwrap();
        let mut files = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
        files.sort_unstable();
        files
    };
    for rule in ["pkg[12].js{,.map}", "pkg{1..2}.js{,.map}"] {
        assert_eq!(list(rule), ["package.json", "pkg3.js"], "{rule}");
    }
    assert_eq!(
        list("*.js{,.map}\n!pkg[12].js{.map,}"),
        ["lib/pkg1.js.map", "package.json", "pkg1.js", "pkg2.js.map"]
    );
}

// npm/cli 7acc3775 ignore-walk passes optional extglobs to minimatch
// with matchBase. Both forms of a later negation can restore a file.
#[test]
fn optional_ignore_groups_keep_order_and_nested_basename_matching() {
    for filename in [".npmignore", ".gitignore"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        materialize(
            root,
            &serde_json::json!({
                "package.json":"{}", "a.js":"", "a.mjs":"", "a.jsx":"",
                "a.ts":"", "a.tsx":"", "keep.js":"", "keep.mjs":"",
                "sub":{"keep.js":"", "test.mjs":"", "x.ts":""}
            }),
        );
        let pkg = serde_json::json!({});
        let list = |rules: &str| {
            fs::write(root.join(filename), rules).unwrap();
            let mut files = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
            files.sort_unstable();
            files
        };
        let files = list("*.?(m)js\n!keep.?(m)js\n");
        let expected = [
            "a.jsx",
            "a.ts",
            "a.tsx",
            "keep.js",
            "keep.mjs",
            "package.json",
            "sub/keep.js",
            "sub/x.ts",
        ];
        assert_eq!(files, expected);
        let files = list("*.@(js|ts)?(x)\n!keep.js\n");
        let expected = [
            "a.mjs",
            "keep.js",
            "keep.mjs",
            "package.json",
            "sub/keep.js",
            "sub/test.mjs",
        ];
        assert_eq!(files, expected);
    }
}

// npm/cli 7acc3775 npm-packlist processPackage globSync and
// ignore-walk minimatch both accept ranges spanning multiple digits.
#[test]
fn decimal_boundaries_keep_padding_and_step_in_both_rule_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    for stem in ["i08", "i09", "i8", "i9", "i10", "i11", "i12"] {
        fs::write(root.join(format!("{stem}.js")), "").unwrap();
    }
    let pkg = serde_json::json!({"files":["i{08..12..2}.js"]});
    let files = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    assert_eq!(files, ["i08.js", "i10.js", "i12.js", "package.json"]);

    let rules = "i{11..8..2}.js\ni8.js\ni09.js\n";
    fs::write(root.join(".npmignore"), rules).unwrap();
    let kept = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
    assert_eq!(kept, files);
}

// npm/cli 7acc3775 npm-packlist processPackage and ignore-walk use
// minimatch for signed sequences in both files and .npmignore.
#[test]
fn signed_ranges_pad_across_zero_in_both_directions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    for stem in ["i-02", "i-01", "i000", "i001", "i002", "i-2", "i2"] {
        fs::write(root.join(format!("{stem}.js")), "").unwrap();
    }
    let pkg = serde_json::json!({"files":["i{-02..02..2}.js"]});
    let files = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    assert_eq!(files, ["i-02.js", "i000.js", "i002.js", "package.json"]);

    let rules = "i{001..-01..2}.js\ni-2.js\ni2.js\n";
    fs::write(root.join(".npmignore"), rules).unwrap();
    let kept = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
    assert_eq!(kept, files);
}

// npm/cli 7acc3775 npm-packlist processPackage uses minimatch's
// integer step for numeric ranges and single-character sequences alike.
#[test]
fn large_steps_include_the_start_and_skip_intermediate_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    for stem in ["i1", "i2", "i301", "i600", "i601", "ia", "ib"] {
        fs::write(root.join(format!("{stem}.js")), "").unwrap();
    }
    let pkg = serde_json::json!({"files":["i{601..1..300}.js","i{a..b..300}.js"]});
    let files = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    let expected = ["i1.js", "i301.js", "i601.js", "ia.js", "package.json"];
    assert_eq!(files, expected);
}

// npm/cli 7acc3775 brace-expansion expandSequence clamps zero
// steps before choosing a direction, including across digit widths.
#[test]
fn zero_step_ranges_select_adjacent_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in ["package.json", "v8.js", "v9.js", "v10.js", "v11.js"] {
        fs::write(root.join(name), "{}").unwrap();
    }
    for rule in ["v{9..10..0}.js", "v{10..9..-0}.js"] {
        let pkg = serde_json::json!({"files":[rule]});
        let paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(paths, ["v10.js", "v9.js", "package.json"]);
    }
}

// npm/cli 7acc3775 brace-expansion expandSequence crosses the ASCII
// case boundary both in npm-packlist globSync and in ignore-walk.
#[test]
fn mixed_case_ranges_share_empty_and_literal_punctuation_choices() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in ["xZ", "xa", "x[", "x]", "x", "x^", "x_", "x`", "xB"] {
        fs::write(root.join(format!("{name}.js")), "").unwrap();
    }
    fs::write(root.join("package.json"), "{}").unwrap();
    let pkg = serde_json::json!({"files":["x{Z..a}.js"]});
    let paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    assert_eq!(paths.len(), 9);
    assert!(paths.iter().all(|name| name != "xB.js"));
    fs::write(root.join(".npmignore"), "x{Z..a}.js\n").unwrap();
    let paths = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
    assert_eq!(paths, ["xB.js", "package.json"]);
}

// npm/cli 7acc3775 brace-expansion expandSequence: a padded step
// activates zero filling without contributing to the width.
#[test]
fn padded_steps_keep_endpoint_width_in_files_and_ignore_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in ["package.json", "v8.js", "v08.js", "v10.js", "v12.js"] {
        fs::write(root.join(name), "{}").unwrap();
    }
    for rule in ["v{8..12..02}.js", "v{12..8..-02}.js"] {
        let pkg = serde_json::json!({"files":[rule]});
        let paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(paths, ["v08.js", "v10.js", "v12.js", "package.json"]);
        fs::write(root.join(".npmignore"), rule).unwrap();
        let paths = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
        assert_eq!(paths, ["v8.js", "package.json"]);
    }
}

// npm/cli 7acc3775 npm-packlist processPackage and ignore-walk expand
// adjacent ranges and ranges next to ordinary comma alternatives.
#[test]
fn adjacent_ranges_apply_to_files_and_ignore_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    let stems = ["a1", "a2", "a3", "b1", "b2", "c1", "c2", "a10", "b10"];
    for stem in stems {
        fs::write(root.join(format!("{stem}.js")), "").unwrap();
    }
    let pkg = serde_json::json!({"files":["{a..b}{1..2}.js"]});
    let files = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    let expected = ["a1.js", "a2.js", "b1.js", "b2.js", "package.json"];
    assert_eq!(files, expected);

    let rules = "{a,b}{3..10}.js\nc{1..2}.js\n";
    fs::write(root.join(".npmignore"), rules).unwrap();
    let kept = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
    assert_eq!(kept, files);
}

// npm/cli 7acc3775 npm-packlist processPackage and ignore-walk use
// minimatch brace expansions, retaining padding and the starting endpoint.
#[test]
fn padded_and_stepped_ranges_apply_to_files_and_ignore_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    for stem in ["i01", "i02", "i03", "i1", "ia", "ib", "ic", "id"] {
        fs::write(root.join(format!("{stem}.js")), "").unwrap();
    }
    let pkg = serde_json::json!({"files":["i{03..01..-2}.js","i{d..a..2}.js"]});
    let files = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    assert_eq!(
        files,
        ["i01.js", "i03.js", "ib.js", "id.js", "package.json"]
    );

    let rules = "i{01..03}.js\n!i{03..01..-2}.js\ni{a..d..2}.js\ni1.js\n";
    fs::write(root.join(".npmignore"), rules).unwrap();
    let kept = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
    assert_eq!(kept, files);
}

// npm/cli 7acc3775 npm-packlist/node_modules/ignore-walk/lib/index.js
// onReadIgnoreFile compiles trimmed positive and negative rules with Minimatch.
#[test]
fn ignore_files_expand_ascending_and_descending_ranges_before_negation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for stem in ["i1", "i2", "i3", "i4", "ia", "ib", "ic"] {
        fs::write(root.join(format!("{stem}.js")), "").unwrap();
    }
    fs::write(root.join("package.json"), "{}").unwrap();
    let rules = "i{1..3}.js\ni{b..a}.js\n!i{2..1}.js\n";
    for file in [".gitignore", ".npmignore"] {
        fs::write(root.join(file), rules).unwrap();
        let files = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
        assert_eq!(files, ["i1.js", "i2.js", "i4.js", "ic.js", "package.json"]);
        fs::remove_file(root.join(file)).unwrap();
    }
}

// npm/npm-packlist v11.3.0 lib/index.js PackWalker injects defaults
// separately from processPackage's root-only lockfile rules.
#[test]
fn child_walkers_apply_default_ignores_relative_to_their_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let tree = serde_json::json!({
        "package.json": "{}",
        ".lock-wscript": {"a.js": ""},
        "build": {"config.gypi": {"b.js": ""}},
        "nested": {
            ".lock-wscript": "",
            ".wafpickle-abc": "",
            "archived-packages": {"f.js": ""},
            "build": {"config.gypi": ""},
            "config": {"config.gypi": ""},
            "other.js": ""
        }
    });
    materialize(root, &tree);
    let files = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
    let expected = [
        "nested/config/config.gypi",
        "nested/other.js",
        "package.json",
    ];
    assert_eq!(files, expected);
}

// npm/npm-packlist v11.3.0 lib/index.js processPackage installs anchored
// lockfile exclusions after the package's files rules.
#[test]
fn strict_lockfile_directories_are_excluded_only_at_the_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let tree = serde_json::json!({
        "package.json": "{}",
        "package-lock.json": {"a.js": ""},
        "yarn.lock": {"b.js": ""},
        "nested": {"yarn.lock": {"c.js": ""}}
    });
    materialize(root, &tree);
    for pkg in [serde_json::json!({}), serde_json::json!({"files":["**"]})] {
        let files = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(files, ["nested/yarn.lock/c.js", "package.json"]);
    }
}

// npm/npm-packlist v11.3.0 lib/index.js processPackage expands
// files entries with globSync before applying the negation prefix.
#[test]
fn file_ranges_select_and_exclude_in_both_directions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in ["package.json", "i1.js", "i2.js", "i3.js", "ia.js", "ib.js"] {
        fs::write(root.join(name), "{}").unwrap();
    }
    for pattern in ["i{1..3}.js", "i{3..1}.js"] {
        let pkg = serde_json::json!({"files":[pattern,"!i{3..2}.js","i{a..b}.js"]});
        let files = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(files, ["i1.js", "ia.js", "ib.js", "package.json"]);
    }
}

// npm/npm-packlist v11.3.0 lib/index.js processPackage expands files
// via globSync before applying positive and negative directory rules.
#[test]
fn files_wildcards_use_utf16_widths_for_unicode_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    let nested = root.join("p/a/漢");
    fs::create_dir_all(&nested).unwrap();
    for tag in ["α", "漢", "𐐨"] {
        fs::write(nested.join(format!("{tag}.js")), "").unwrap();
        fs::write(root.join(format!("pkg-{tag}.js")), "").unwrap();
        fs::write(root.join(format!("漢{tag}字.js")), "").unwrap();
        let dir = root.join(format!("dir-{tag}"));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("a.js"), "").unwrap();
    }
    for (files, expected) in [
        (vec!["pkg-?.js"], vec!["pkg-α.js", "pkg-漢.js"]),
        (vec!["pkg-??.js"], vec!["pkg-𐐨.js"]),
        (vec!["pkg-[!z]?.js"], vec!["pkg-𐐨.js"]),
        (vec!["pkg-*.js", "!pkg-?.js"], vec!["pkg-𐐨.js"]),
        (vec!["dir-?"], vec!["dir-α/a.js", "dir-漢/a.js"]),
        (vec!["dir-??/*"], vec!["dir-𐐨/a.js"]),
        (vec!["漢?字.js"], vec!["漢α字.js", "漢漢字.js"]),
        (vec!["漢??字.js"], vec!["漢𐐨字.js"]),
        (vec!["漢[!z]?字.js"], vec!["漢𐐨字.js"]),
        (vec!["p/*/漢/?.js"], vec!["p/a/漢/α.js", "p/a/漢/漢.js"]),
        (vec!["p/*/漢/??.js"], vec!["p/a/漢/𐐨.js"]),
        (vec!["p/*/漢/???.js"], vec![]),
        (vec!["**/漢/?.js"], vec!["p/a/漢/α.js", "p/a/漢/漢.js"]),
        (vec!["p/a/**/漢/??.js"], vec!["p/a/漢/𐐨.js"]),
        (vec!["p/**/漢/???.js"], vec![]),
        (vec!["p/*/*/[![:cntrl:]]?.js"], vec![]),
        (
            vec!["p/*/*/[![:cntrl:]].js"],
            vec!["p/a/漢/α.js", "p/a/漢/漢.js", "p/a/漢/𐐨.js"],
        ),
        (
            vec!["pkg-[[:alpha:]].js"],
            vec!["pkg-α.js", "pkg-漢.js", "pkg-𐐨.js"],
        ),
        (vec!["pkg-*.js", "!pkg-[[:alpha:]].js"], vec![]),
        // npm-packlist's globSync uses Unicode mode for POSIX cntrl.
        (vec!["pkg?[[:cntrl:]].js"], vec![]),
        (vec!["pkg?[![:cntrl:]]?.js"], vec![]),
        (
            vec!["pkg?[![:cntrl:]].js"],
            vec!["pkg-α.js", "pkg-漢.js", "pkg-𐐨.js"],
        ),
    ] {
        let pkg = serde_json::json!({"files":files});
        let mut paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(paths.pop().as_deref(), Some("package.json"));
        paths.sort_unstable();
        assert_eq!(paths, expected);
    }
}

// npm/npm-packlist v11.3.0 processPackage delegates POSIX classes to
// globSync. Its nocase default follows the host for magic patterns.
#[test]
fn files_posix_classes_keep_native_case_and_exclude_symbols_from_punctuation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for file in ["package.json", "α.js", "Δ.js", "漢.js", "+.js", "_.js"] {
        fs::write(root.join(file), "{}").unwrap();
    }
    let pkg = serde_json::json!({"files":["[[:upper:]].js","[[:punct:]].js"]});
    let mut paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    paths.sort_unstable();
    if cfg!(any(windows, target_os = "macos")) {
        assert_eq!(paths, ["_.js", "package.json", "Δ.js", "α.js"]);
    } else {
        assert_eq!(paths, ["_.js", "package.json", "Δ.js"]);
    }
}

// npm/npm-packlist v11.3.0 processPackage and ignore-walk apply
// minimatch to files and .npmignore respectively. Neither expands {a}.
#[test]
fn singleton_braces_are_literal_beside_file_alternatives() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let named = ["pkg{a}1.js", "pkg{a}2.js", "package.json"];
    let plain = ["pkga1.js", "pkga2.js", "package.json"];
    for name in named.into_iter().chain(plain) {
        fs::write(root.join(name), "{}").unwrap();
    }
    let list = |pkg| modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    for rule in ["pkg{a}{1,2}.js", "{pkg,one}{a}[12].js", "pkg{a}[12].js"] {
        let pkg = serde_json::json!({"files":[rule]});
        assert_eq!(list(pkg), named);
        let pkg = serde_json::json!({"files":["pkg*.js", format!("!{rule}")]});
        assert_eq!(list(pkg), plain);
        fs::write(root.join(".npmignore"), rule).unwrap();
        assert_eq!(list(serde_json::json!({})), plain);
    }
}

// npm/cli 7acc3775 brace-expansion expand_ leaves the tail literal
// after a singleton with no later comma, including in ignore-walk.
#[test]
fn singleton_brace_position_controls_later_file_ranges() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let first = "pkg{a}{1..2}.js";
    let last = "pkg{1..2}{a}.js";
    for name in ["package.json", first, "pkg1{a}.js", "pkg2{a}.js"] {
        fs::write(root.join(name), "{}").unwrap();
    }
    let list = |pkg| modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    let plain = [first, "package.json"];
    let expanded = ["pkg1{a}.js", "pkg2{a}.js", "package.json"];
    assert_eq!(list(serde_json::json!({"files":[first]})), plain);
    assert_eq!(list(serde_json::json!({"files":[last]})), expanded);
    fs::write(root.join(".npmignore"), first).unwrap();
    assert_eq!(list(serde_json::json!({})), expanded);
    fs::write(root.join(".npmignore"), last).unwrap();
    assert_eq!(list(serde_json::json!({})), plain);
}

// npm/npm-packlist v11.3.0 processPackage uses globSync. The glob
// defaults in npm/cli 7acc3775 use nocase for Windows and macOS.
#[test]
fn files_wildcards_use_native_glob_case_for_both_signs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}", "base.js":"", "extra.JS":"", "skip-Doc.js":"", "extra.txt":""
        }),
    );
    let pkg = serde_json::json!({"files":["*.js", "!skip-*.JS"]});
    let paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    if cfg!(any(windows, target_os = "macos")) {
        assert_eq!(paths, ["base.js", "extra.JS", "package.json"]);
    } else {
        assert_eq!(paths, ["base.js", "skip-Doc.js", "package.json"]);
    }
}

// npm/npm-packlist v11.3.0 test/package-json-files-with-slashes.js
// "package with slash files" and test/package-json-directory-glob.js,
// extended to internal separators and dot components.
#[test]
fn file_patterns_normalize_internal_separators_before_negation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}",
            "lib":{"sub":{"a.js":"", "b.js":"", "other.txt":""}, "top.js":""},
            "outside.js":""
        }),
    );
    for files in [
        vec!["lib//sub/./*.js", "!lib/./sub/b.js"],
        vec!["./lib/./sub/.", "!lib///sub/b.js", "!lib//sub/other.txt"],
        vec!["lib//*/a.js"],
        vec!["/./lib/sub/a.js"],
        vec!["/./lib/sub/*.js", "!/./lib/sub/b.js"],
        vec!["absent/../lib/sub/a.js"],
        vec!["/absent/../lib/sub/a.js"],
        vec!["/lib/sub/*.js", "!/lib/sub/absent/../b.js"],
        vec!["/lib/sub/a.js", "/lib/../../outside.js"],
        vec!["lib/*/../sub/*.js", "!lib/sub/absent/../b.js"],
        vec!["lib/sub/a.js", "../outside.js", "lib/../../outside.js"],
    ] {
        let pkg = serde_json::json!({"files":files});
        let paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(paths, ["lib/sub/a.js", "package.json"]);
    }
}

// npm/npm-packlist v11.3.0 lib/index.js processPackage calls globSync
// with windowsPathsNoEscape unset, even when packaging on Windows.
#[test]
fn files_escapes_do_not_expand_into_a_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}",
            "src":{"file.js":"", "other.js":""},
            "srcfile.js":""
        }),
    );
    for pattern in [r"src\*.js", r"src\/file.js"] {
        let pkg = serde_json::json!({"files":[pattern]});
        let paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(paths, ["package.json"]);
    }
    let pkg = serde_json::json!({"files":[r"src\file.js"]});
    let paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    assert_eq!(paths, ["srcfile.js", "package.json"]);

    // Also retain the native-separator exclusion for existing packages.
    let pkg = serde_json::json!({"files":["src", "srcfile.js", r"!src\file.js"]});
    let paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    assert_eq!(paths, ["src/other.js", "package.json"]);
}

// npm/npm-packlist v11.3.0 lib/index.js processPackage uses globSync
// per entry, allowing different glob features in each path segment.
#[test]
fn files_ranges_and_classes_can_precede_extglobs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    for dir in ["lib1", "lib2", "lib3"] {
        let sub = root.join(dir);
        fs::create_dir(&sub).unwrap();
        for name in ["a.js", "a.jsx", "a.ts", "b.tsx", "a.css"] {
            fs::write(sub.join(name), "").unwrap();
        }
    }
    let files = [
        "lib{1..2}/*.@(js|ts)?(x)",
        "!lib[12]/@(a|b).ts?(x)",
        "!lib{1,2}/@(a|b).js",
    ];
    let pkg = serde_json::json!({"files":files});
    let paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    assert_eq!(paths, ["package.json", "lib1/a.jsx", "lib2/a.jsx"]);
}

// npm/npm-packlist v11.3.0 processPackage, globSync with dot:true.
#[test]
fn basename_exclusions_match_wildcards_in_recursive_files_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}",
            "lib":{
                "demo.test.js":"", "one.spec.js":"", "index.js":"",
                "e2e.test.js.js":"", ".test.js":"", "unit1.js":"", "unit12.js":"",
                "sub":{"test-one.jsx":"", "vendor.spec.js":"", "main.mjs":"", "main.js":""}
            }
        }),
    );
    let list = |suffix: &str| {
        let pattern = format!("lib/**/!(*.test|*.spec|test-*|unit?).{suffix}");
        let pkg = serde_json::json!({"files":[pattern]});
        let mut paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        paths.sort_unstable();
        paths
    };
    let expected = [
        "lib/e2e.test.js.js",
        "lib/index.js",
        "lib/sub/main.js",
        "lib/unit12.js",
        "package.json",
    ];
    assert_eq!(list("js"), expected);
    let expected = [
        "lib/index.js",
        "lib/sub/main.js",
        "lib/sub/main.mjs",
        "lib/unit12.js",
        "package.json",
    ];
    assert_eq!(list("*"), expected);
}

// npm/npm-packlist v11.3.0 lib/index.js processPackage expands files
// with globSync({ dot: true }) before applying the rule sign.
#[test]
fn files_repeat_complete_literal_alternatives_before_exclusions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}",
            "lib":{
                "entry-abc.js":"", "entry-abab.js":"", "entry-abbc.js":"",
                "entry-aa.js":"", "entry-a.js":"", "entry-.js":"",
                "entry-ac.js":"", "entry-a.js.js":"", ".js":"", "ab.js":"",
                "sub":{"entry-bc.js":""}
            }
        }),
    );
    let list = |files: &[&str]| {
        let pkg = serde_json::json!({"files":files});
        let mut paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        paths.sort_unstable();
        paths
    };
    let expected = [
        "lib/entry-a.js",
        "lib/entry-aa.js",
        "lib/entry-abab.js",
        "lib/entry-abbc.js",
        "lib/entry-abc.js",
        "lib/sub/entry-bc.js",
        "package.json",
    ];
    assert_eq!(list(&["lib/**/entry-+(a|ab|bc).js"]), expected);
    let expected = [
        "lib/entry-.js",
        "lib/entry-a.js",
        "lib/entry-aa.js",
        "lib/entry-abbc.js",
        "lib/entry-abc.js",
        "package.json",
    ];
    let files = ["lib/entry-*(a|ab|bc).js", "!lib/entry-+(ab).js"];
    assert_eq!(list(&files), expected);
    let expected = ["lib/.js", "lib/ab.js", "package.json"];
    assert_eq!(list(&["lib/*(ab).js"]), expected);
}

// npm/cli 7acc3775 npm-packlist processPackage passes the complete
// basename to globSync, including a literal stem before a negated group.
#[test]
fn negative_file_groups_start_after_the_literal_stem() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}",
            "lib":{
                "demo-dev.js":"", "demo-.js":"", "demo-prod.js":"",
                "demo-dev.min.js":"", "demo-dev.js.js":"", "other.js":"",
                "sub":{"demo-test.js":"", "demo-verbose.js":""}
            }
        }),
    );
    let list = |files: &[&str]| {
        let pkg = serde_json::json!({"files":files});
        let mut paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        paths.sort_unstable();
        paths
    };
    let expected = [
        "lib/demo-.js",
        "lib/demo-dev.js.js",
        "lib/demo-dev.min.js",
        "lib/demo-prod.js",
        "lib/sub/demo-verbose.js",
        "package.json",
    ];
    assert_eq!(list(&["lib/**/demo-!(dev|test).js"]), expected);
    let expected = [
        "lib/demo-dev.js",
        "lib/demo-dev.js.js",
        "lib/demo-dev.min.js",
        "lib/other.js",
        "lib/sub/demo-test.js",
        "package.json",
    ];
    assert_eq!(list(&["lib", "!lib/**/demo-!(dev*|test).js"]), expected);
    assert_eq!(list(&["lib/!(other|demo)-prod.js"]), ["package.json"]);
    let expected = [
        "lib/demo-.js",
        "lib/demo-dev.js",
        "lib/demo-dev.js.js",
        "lib/demo-dev.min.js",
        "lib/demo-prod.js",
        "package.json",
    ];
    assert_eq!(list(&["lib/!(other|test)-*.js"]), expected);
}

// npm/cli 7acc3775 npm-packlist processPackage evaluates globSync with
// dot:true before applying a files[] entry's own inclusion or exclusion.
#[test]
fn negative_basename_groups_are_independent_of_the_files_rule_sign() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}",
            "lib":{
                "test.js":"", "spec.js":"", "base.js":"", ".hidden.js":"",
                "test-helper.js":"", "spec.mjs":"", ".js":"", "test.js.js":"",
                "sub":{"sub.js":""}
            }
        }),
    );
    let list = |files: &[&str]| {
        let pkg = serde_json::json!({"files":files});
        let mut paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        paths.sort_unstable();
        paths
    };
    let expected = [
        "lib/.hidden.js",
        "lib/.js",
        "lib/base.js",
        "lib/test-helper.js",
        "lib/test.js.js",
        "package.json",
    ];
    assert_eq!(list(&["lib/!(test|spec).js"]), expected);
    assert_eq!(list(&["lib/!(test|spec).@(js|mjs)"]), expected);
    assert_eq!(
        list(&["lib/*.@(js|mjs)", "!lib/!(test|spec).@(js|mjs)"]),
        [
            "lib/spec.js",
            "lib/spec.mjs",
            "lib/test.js",
            "package.json",
        ]
    );
    // Minimatch appends the wildcard suffix to each negative arm.
    let production = ["lib/.hidden.js", "lib/.js", "lib/base.js", "package.json"];
    assert_eq!(list(&["lib/!(test|spec)*.js"]), production);
    assert_eq!(
        list(&["lib/*.js", "!lib/!(test|spec)*.js"]),
        [
            "lib/spec.js",
            "lib/test-helper.js",
            "lib/test.js",
            "lib/test.js.js",
            "package.json",
        ]
    );
    assert_eq!(
        list(&["lib/!(test|spec)*"]),
        [
            "lib/.hidden.js",
            "lib/.js",
            "lib/base.js",
            "lib/sub/sub.js",
            "package.json",
        ]
    );
    assert_eq!(
        list(&["lib/*.js", "!lib/!(test|spec).js"]),
        ["lib/spec.js", "lib/test.js", "package.json"]
    );
    let mut expected = expected.to_vec();
    expected.extend(["lib/spec.mjs", "lib/sub/sub.js"]);
    expected.sort_unstable();
    assert_eq!(list(&["lib/!(test.js|spec.js)"]), expected);
}

// npm/npm-packlist v11.3.0 processPackage calls globSync on both
// positive and negated files entries before creating ignore-walk rules.
#[test]
fn files_extglobs_expand_optional_suffixes_and_alternatives_before_exclusion() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    for name in ["a.js", "a.jsx", "a.ts", "a.tsx", "b.js", "b.mjs", "b.css"] {
        fs::write(root.join(name), "").unwrap();
    }
    for (rules, expected) in [
        (
            serde_json::json!(["*.@(ts|js)?(x)", "!b.@(js|ts)"]),
            vec!["a.js", "package.json", "a.jsx", "a.ts", "a.tsx"],
        ),
        (
            serde_json::json!(["*.?(m)js"]),
            vec!["a.js", "b.js", "package.json", "b.mjs"],
        ),
        (
            serde_json::json!(["@(*.js)"]),
            vec!["a.js", "b.js", "package.json"],
        ),
        (
            serde_json::json!(["@(?).js"]),
            vec!["a.js", "b.js", "package.json"],
        ),
        (
            serde_json::json!(["*.js", "!@(b.*)"]),
            vec!["a.js", "package.json"],
        ),
        (
            serde_json::json!(["@(a.?)s"]),
            vec!["a.js", "package.json", "a.ts"],
        ),
        (
            serde_json::json!(["@(*.js|*.ts)"]),
            vec!["a.js", "b.js", "package.json", "a.ts"],
        ),
    ] {
        let pkg = serde_json::json!({"files":rules});
        assert_eq!(modpkg_npm_packlist::packlist(root, &pkg).unwrap(), expected);
    }
}

// npm/npm-packlist v11.3.0 lib/index.js processPackage emits file and
// directory rules in declaration order. The last matching rule wins.
#[test]
fn later_file_rules_can_reopen_or_reexclude_a_directory_member() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}", "other":{"x.js":""},
            "lib":{"a.js":"", "b.js":"", "sub":{"c.js":"", "d.js":""}}
        }),
    );
    let (a, b, c, d) = ("lib/a.js", "lib/b.js", "lib/sub/c.js", "lib/sub/d.js");
    for (rules, mut expected) in [
        (vec!["lib", "!lib/sub", c], vec![a, b, c]),
        (vec![c, "!lib", a], vec![a]),
        (
            vec!["lib/**/*.js", "!lib/sub/c.js", "lib/sub"],
            vec![a, b, c, d],
        ),
        (
            vec!["lib", "!lib/sub", "lib/sub", "!lib/sub/d.js"],
            vec![a, b, c],
        ),
    ] {
        expected.push("package.json");
        let pkg = serde_json::json!({"files":rules});
        assert_eq!(modpkg_npm_packlist::packlist(root, &pkg).unwrap(), expected);
    }
}

// npm/npm-packlist v11.3.0 processPackage, non-expanding brace forms.
#[test]
fn literal_file_entries_with_braces_do_not_select_unbraced_siblings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in ["package.json", "index.js", "index.min.js"] {
        fs::write(root.join(name), "{}").unwrap();
    }
    for name in ["index{.min}.js", "index{}.js", "index{.js", "index}.js"] {
        fs::write(root.join(name), "").unwrap();
        let pkg = serde_json::json!({"files":[name]});
        let files = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(files, [name, "package.json"]);
    }
}

// npm/npm-packlist v11.3.0 processPackage applies globSync to
// independent classes, braces and extglobs on entries of either sign.
#[test]
fn file_classes_and_extglobs_share_a_segment() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    for name in ["p1", "p1a", "p1b", "p2", "p2a", "p2b", "pa1", "pb2"] {
        fs::write(root.join(name), "").unwrap();
    }
    for files in [
        ["p[12]@(a|b)", "!p[12]?(a)", "p@(a|b)[12]"],
        ["p{1..2}@(a|b)", "!p{1,2}?(a)", "p@(a|b){1,2}"],
        ["p@([12]a|[12]b)", "!p?([12]a)", "p@([ab]1|[ab]2)"],
    ] {
        let pkg = serde_json::json!({"files":files});
        let files = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(files, ["p1b", "p2b", "pa1", "pb2", "package.json"]);
    }
    // npm/cli 7acc3775 ignore-walk passes these same groups to minimatch.
    for ignore in [
        "p{1..2}@(a|b)\n!p{1,2}?(a)\np@(a|b){1,2}",
        "p@([12]a|[12]b)\n!p?([12]a)\np@([ab]1|[ab]2)",
    ] {
        fs::write(root.join(".npmignore"), ignore).unwrap();
        let files = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
        assert_eq!(files, ["p1", "p1a", "p2", "p2a", "package.json"]);
    }
}

// npm/cli 7acc3775 minimatch braceExpand runs before class matching
// for npm-packlist processPackage's globSync calls.
#[test]
fn file_sequences_after_character_classes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    for name in ["p1a", "p2a", "p1b", "p2b", "p3a", "p1a..b"] {
        fs::write(root.join(name), "").unwrap();
    }
    for rule in ["p[12]{a..b}", "p[!3]{a..b}", "p[1-2]{b..a}"] {
        let pkg = serde_json::json!({"files":[rule]});
        let files = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(files, ["p1a", "p1b", "p2a", "p2b", "package.json"]);
    }
}

// npm/cli 7acc3775 brace-expansion preserves dollar-prefixed
// groups during globSync expansion of the files field.
#[test]
fn dollar_prefixed_file_groups_are_literal() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    for name in ["${1..2}", "${a,b}", "${v}1", "${v}2", "$1", "$2", "$a"] {
        fs::write(root.join(name), "").unwrap();
    }
    for (rule, expected) in [
        ("${1..2}", vec!["${1..2}", "package.json"]),
        ("${a,b}", vec!["${a,b}", "package.json"]),
        ("${v}{1..2}", vec!["${v}1", "${v}2", "package.json"]),
    ] {
        let pkg = serde_json::json!({"files":[rule]});
        let files = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(files, expected);
    }
}

// npm/npm-packlist v11.3.0 processPackage uses globSync. Reversed
// ranges in one class leave the other members available to both signs.
#[test]
fn files_keep_class_members_beside_descending_ranges() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in ["package.json", "a.js", "b.js", "z.js"] {
        fs::write(root.join(name), "{}").unwrap();
    }
    for (files, expected) in [
        (vec!["[z-ab].js"], vec!["b.js"]),
        (vec!["[!z-a].js"], vec![]),
        (vec!["*.js", "![bz-a].js"], vec!["a.js", "z.js"]),
    ] {
        let pkg = serde_json::json!({"files":files});
        let mut paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(paths.pop().as_deref(), Some("package.json"));
        paths.sort_unstable();
        assert_eq!(paths, expected);
    }
}

// npm/npm-packlist v11.3.0 processPackage and npm/cli 7acc3775
// ignore-walk both preserve lone braces before minimatch expansion.
#[test]
fn unmatched_braces_in_files_and_ignores_keep_adjacent_classes_and_commas() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let names = ["p{a.js", "p{b.js", "p{a,x.js", "p}b,x.js", "pa.js"];
    fs::write(root.join("package.json"), "{}").unwrap();
    for name in names {
        fs::write(root.join(name), "{}").unwrap();
    }
    for (pattern, expected) in [
        ("p{[ab].js", vec!["p{a.js", "p{b.js"]),
        ("p{*,x.js", vec!["p{a,x.js"]),
        ("p}[ab],x.js", vec!["p}b,x.js"]),
    ] {
        let pkg = serde_json::json!({"files":[pattern]});
        let mut paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(paths.pop().as_deref(), Some("package.json"));
        paths.sort_unstable();
        assert_eq!(paths, expected);
    }

    let rules = "p{[ab].js\np{*,x.js\np}[ab],x.js";
    fs::write(root.join(".npmignore"), rules).unwrap();
    let pkg = serde_json::json!({});
    let paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    assert_eq!(paths, ["pa.js", "package.json"]);
}

// npm/npm-packlist v11.3.0 processPackage expands both signs with
// globSync, where an unclosed bracket matches the literal character.
#[test]
fn files_keep_unclosed_brackets_in_globs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in ["package.json", "tmp[0.js", "tmp[0a.js", "tmp0.js"] {
        fs::write(root.join(name), "{}").unwrap();
    }
    for (files, expected) in [
        (vec!["tmp[0.js"], vec!["tmp[0.js"]),
        (vec!["tmp[0*.js"], vec!["tmp[0.js", "tmp[0a.js"]),
        (vec!["*.js", "!tmp[0*.js"], vec!["tmp0.js"]),
    ] {
        let pkg = serde_json::json!({"files":files});
        let mut paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(paths.pop().as_deref(), Some("package.json"));
        paths.sort_unstable();
        assert_eq!(paths, expected);
    }
}

// npm/cli 7acc3775 brace-expansion rejects mixed endpoints and
// non-numeric strides before globSync interprets the files field.
#[test]
fn malformed_ranges_keep_the_braces_in_file_names() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    for range in ["1..x", "1...3", "one..two", "1..3..x"] {
        let literal = format!("index{{{range}}}.js");
        fs::write(root.join(&literal), "").unwrap();
        fs::write(root.join(format!("index{range}.js")), "").unwrap();
        let pkg = serde_json::json!({"files":[literal]});
        let paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(paths, [literal.as_str(), "package.json"]);
    }
}

// npm/npm-packlist v11.3.0 lib/index.js processPackage calls globSync
// on positive and negated entries with the same brace expansion.
#[test]
fn files_preserves_empty_alternatives_in_braces() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in ["package.json", "index.js", "index.min.js", "other.js"] {
        fs::write(root.join(name), "{}").unwrap();
    }
    for entry in ["index{,.min}.js", "index{.min,}.js"] {
        let pkg = serde_json::json!({"files":[entry]});
        let files = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(files, ["index.js", "index.min.js", "package.json"]);

        let pkg = serde_json::json!({"files":["*.js", format!("!{entry}")]});
        let files = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
        assert_eq!(files, ["other.js", "package.json"]);
    }
}

// npm/npm-packlist v11.3.0 lib/index.js processPackage and
// test/package-json-empty.js:47, at the files iterable boundary.
#[test]
fn truthy_files_fields_cannot_fall_back_to_packing_everything() {
    let tmp = tempfile::tempdir().unwrap();
    materialize(
        tmp.path(),
        &serde_json::json!({"package.json":"{}", "x":"", "y":"", "xy":"", "z":""}),
    );
    let list = |files| {
        let pkg = serde_json::json!({"files":files});
        modpkg_npm_packlist::packlist(tmp.path(), &pkg)
    };
    for field in ["xy", "xyxy"] {
        assert_eq!(
            list(Value::from(field)).unwrap(),
            ["x", "y", "package.json"]
        );
    }
    for field in [Value::Null, false.into(), 0.into(), "".into()] {
        let files = list(field).unwrap();
        assert_eq!(files, ["x", "xy", "y", "z", "package.json"]);
    }
    for field in [Value::Bool(true), 1.into(), serde_json::json!({})] {
        let error = list(field).unwrap_err();
        assert_eq!(error.to_string(), "files is not iterable");
    }
}

// npm/npm-packlist v11.3.0 lib/index.js processPackage distinguishes
// non-string entries from glob syntax errors, which it silently drops.
#[test]
fn invalid_file_entries_fail_before_glob_expansion() {
    let tmp = tempfile::tempdir().unwrap();
    for (entry, expected) in [
        (
            Value::Null,
            "Cannot read properties of null (reading 'startsWith')",
        ),
        (false.into(), "entry.startsWith is not a function"),
        (0.into(), "entry.startsWith is not a function"),
        (serde_json::json!({}), "entry.startsWith is not a function"),
        (serde_json::json!([]), "entry.startsWith is not a function"),
    ] {
        let pkg = serde_json::json!({"files":["index.js", entry]});
        let error = modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap_err();
        assert_eq!(error.to_string(), expected);
    }
}

// npm/npm-packlist v11.3.0 test/package-json-main.js "follows npm package
// ignoring rules" and processPackage's strict main/browser rules.
#[test]
fn main_and_browser_keep_dot_components_in_strict_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let mut pkg = serde_json::json!({
        "name":"demo","files":[],"main":"./entry.js","browser":"./browser.js",
        "bin":{"demo":"./cli.js"}
    });
    materialize(
        tmp.path(),
        &serde_json::json!({
            "package.json":pkg.to_string(),"entry.js":"","browser.js":"","cli.js":""
        }),
    );
    let list = |pkg: &Value| modpkg_npm_packlist::packlist(tmp.path(), pkg).unwrap();
    assert_eq!(list(&pkg), ["cli.js", "package.json"]);
    pkg["main"] = "/entry.js".into();
    pkg["browser"] = "browser.js/".into();
    assert_eq!(list(&pkg), ["cli.js", "entry.js", "package.json"]);
    pkg["files"] = serde_json::json!(["./browser.js"]);
    assert_eq!(
        list(&pkg),
        ["browser.js", "cli.js", "entry.js", "package.json"]
    );
}

// npm/npm-packlist v11.3.0 processPackage feeds bin targets to
// ignore-walk as strict rules after npm-normalize-package-bin.
#[test]
fn bin_rules_preserve_directory_markers_and_trim_trailing_whitespace() {
    let tmp = tempfile::tempdir().unwrap();
    materialize(
        tmp.path(),
        &serde_json::json!({"package.json":"{}", "bin":{"cli.js":""}}),
    );
    let list = |target: &str| {
        let pkg = serde_json::json!({"name":"demo","files":[],"bin":{"demo":target}});
        modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap()
    };
    for path in ["bin/cli.js/", "bin/cli.js///", "bin/cli.js/ "] {
        assert_eq!(list(path), ["package.json"]);
    }
    for path in ["bin//cli.js", "bin/cli.js  ", "bin/cli.js\u{feff}"] {
        assert_eq!(list(path), ["bin/cli.js", "package.json"]);
    }
}

// npm/npm-packlist v11.3.0 test/package-json-main.js and processPackage
// use ignore-walk's minimatch slashSplit on the strict entry points.
#[test]
fn strict_entry_points_collapse_separator_runs_but_keep_directory_markers() {
    let tmp = tempfile::tempdir().unwrap();
    let mut pkg = serde_json::json!({
        "name":"demo","files":[],"main":"src//main.js","browser":"src///sub//entry.js"
    });
    materialize(
        tmp.path(),
        &serde_json::json!({
            "package.json":pkg.to_string(),
            "src":{"main.js":"","other.js":"","sub":{"entry.js":""}}
        }),
    );
    let list = |pkg: &Value| modpkg_npm_packlist::packlist(tmp.path(), pkg).unwrap();
    let expected = ["src/sub/entry.js", "src/main.js", "package.json"];
    assert_eq!(list(&pkg), expected);
    pkg["main"] = "src//main.js/".into();
    pkg["browser"] = "src/./sub//entry.js".into();
    assert_eq!(list(&pkg), ["package.json"]);
}

// npm/cli 7acc3775 npm-packlist processPackage injects !/main and
// !/browser before ignore-walk trims and minimatch folds each rule.
#[test]
fn strict_entry_points_preserve_leading_spaces_and_resolve_local_parent_pairs() {
    let tmp = tempfile::tempdir().unwrap();
    materialize(
        tmp.path(),
        &serde_json::json!({
            "package.json":"{}", "src":{"main.js":"","sub":{"entry.js":""}}
        }),
    );
    let list = |main: &str, browser: &str| {
        let pkg = serde_json::json!({"files":[], "main":main, "browser":browser});
        modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap()
    };
    assert_eq!(
        list("src/main.js\u{feff}", "src/sub/entry.js\u{85}"),
        ["src/main.js", "package.json"]
    );
    assert_eq!(
        list(" src/main.js", "src/sub/entry.js\t"),
        ["src/sub/entry.js", "package.json"]
    );
    assert_eq!(
        list("src/absent/../main.js", "tmp/../src/sub/entry.js"),
        ["src/sub/entry.js", "src/main.js", "package.json"]
    );
    assert_eq!(
        list("../src/main.js", "tmp/../../src/sub/entry.js"),
        ["package.json"]
    );
}

// npm/npm-packlist v11.3.0 test/package-json-main.js:52 and
// test/package-json-bin-multiple.js:37, with different on-disk spelling.
#[test]
fn required_entry_points_use_case_insensitive_matching() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({
        "name":"demo","files":[],"main":"main.js","browser":"browser.js",
        "bin":{"demo":"cli.JS","other":"docs/tool.js"}
    });
    materialize(
        tmp.path(),
        &serde_json::json!({
            "package.json":pkg.to_string(),
            "main.JS":"","CLI.js":"","Browser.js":"","other.js":"",
            "Docs":{"tool.JS":"","extra.js":""}
        }),
    );
    let files = modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap();
    let expected = [
        "Browser.js",
        "CLI.js",
        "main.JS",
        "Docs/tool.JS",
        "package.json",
    ];
    assert_eq!(files, expected);
}

// npm/npm-packlist v11.3.0 lib/index.js processPackage applies main,
// browser and bin after root defaults. Child walkers reapply defaults.
#[test]
fn explicit_entry_points_only_override_root_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({
        "name":"demo", "files":[], "main":"main.orig", "browser":"build/config.gypi",
        "bin":{"tool":"archived-packages/tool.js", "child":"nested/child.orig",
            "nested":"nested/build/config.gypi"}
    });
    materialize(
        root,
        &serde_json::json!({
            "package.json":pkg.to_string(), "package-lock.json":"{}",
            "main.orig":"", "other.orig":"", "build":{"config.gypi":""},
            "archived-packages":{"tool.js":"", "other.js":""},
            "nested":{"child.orig":"", "build":{"config.gypi":""}}
        }),
    );
    let mut paths = modpkg_npm_packlist::packlist(root, &pkg).unwrap();
    paths.sort_unstable();
    let expected = [
        "archived-packages/tool.js",
        "build/config.gypi",
        "main.orig",
        "package.json",
    ];
    assert_eq!(paths, expected);
}

// npm/npm-packlist v11.3.0 processPackage passes main, browser and
// bin paths through ignore-walk's case-insensitive minimatch rules.
#[test]
fn strict_entry_points_use_single_character_case_matching() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({
        "files":[], "main":"Β.js", "browser":"Σ.js",
        "bin":{"a":"Σ.ts", "b":"s.js", "c":"ß.txt"}
    });
    materialize(
        tmp.path(),
        &serde_json::json!({
            "package.json":pkg.to_string(),
            "β.js":"", "ς.js":"", "σ.TS":"", "ſ.js":"", "ẞ.txt":"", "δ.js":""
        }),
    );
    let mut files = modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap();
    files.sort_unstable();
    assert_eq!(files, ["package.json", "β.js", "ς.js", "σ.TS"]);
}

// npm/npm-packlist v11.3.0 test/package-json-bin-multiple.js, extended
// to many commands and duplicate aliases for the same on-disk path.
#[test]
fn many_bin_aliases_include_each_declared_file_once() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("Tools")).unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::write(root.join("Tools/extra.js"), "").unwrap();
    let mut pkg = serde_json::json!({"name":"demo","files":[],"bin":{}});
    let mut expected = Vec::new();
    for i in 0..64 {
        let path = format!("Tools/Command{i:02}.js");
        fs::write(root.join(&path), "").unwrap();
        pkg["bin"][format!("cmd{i}")] = path.to_ascii_lowercase().into();
        pkg["bin"][format!("alias{i}")] = path.to_ascii_uppercase().into();
        expected.push(path);
    }
    expected.push("package.json".into());
    assert_eq!(modpkg_npm_packlist::packlist(root, &pkg).unwrap(), expected);
}

// npm/npm-packlist v11.3.0 test/cannot-exclude-readme.js plus the strict
// document patterns in lib/index.js when a default ignore also matches.
#[test]
fn strict_documents_override_default_ignores_only_at_the_root() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({"files":[]});
    materialize(
        tmp.path(),
        &serde_json::json!({
            "package.json":pkg.to_string(),
            "README.orig":"",
            "COPYING.txt.orig":"",
            "license.txt~":"",
            "licence.md$":"",
            "nested":{"README.orig":""},
            "other.orig":""
        }),
    );
    let files = modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap();
    assert_eq!(files, ["package.json", "COPYING.txt.orig", "README.orig"]);
}

// npm/npm-packlist v11.3.0 lib/index.js defaults and ignore-walk
// nocase rules. An explicit top-level files entry can still opt in.
#[test]
fn ignore_file_defaults_match_case_variants_at_every_depth() {
    for files in [None, Some("nested"), Some(".GITIGNORE")] {
        let tmp = tempfile::tempdir().unwrap();
        let mut pkg = serde_json::json!({});
        if let Some(path) = files {
            pkg["files"] = serde_json::json!([path]);
        }
        materialize(
            tmp.path(),
            &serde_json::json!({
                "package.json":pkg.to_string(),
                ".GITIGNORE":"",
                ".NpmIgnore":"",
                "nested":{".GitIgnore":"",".NPMIGNORE":"","a.txt":""}
            }),
        );
        let paths = modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap();
        if files == Some(".GITIGNORE") {
            assert_eq!(paths, [".GITIGNORE", "package.json"]);
        } else {
            assert_eq!(paths, ["package.json", "nested/a.txt"]);
        }
    }
}

// npm/npm-packlist v11.3.0 lib/index.js defaults: ".*.swp"
// requires two distinct dots, even when the star matches no characters.
#[test]
fn swap_pattern_keeps_the_bare_dotfile() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({});
    materialize(
        tmp.path(),
        &serde_json::json!({
            "package.json":"{}",
            ".swp":"",
            "..swp":"",
            ".a.swp":"",
            "nested":{".swp":"", ".a.swp":""}
        }),
    );
    let files = modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap();
    assert_eq!(files, [".swp", "nested/.swp", "package.json"]);
}

// npm/cli 7acc3775 npm-packlist's ignore-walk v9.0.0
// lib/index.js onReadIgnoreFile enables nocase even on Linux.
#[test]
fn ignore_file_matches_and_negations_ignore_case() {
    for name in [".npmignore", ".gitignore"] {
        let tmp = tempfile::tempdir().unwrap();
        let pkg = serde_json::json!({});
        materialize(
            tmp.path(),
            &serde_json::json!({
                "package.json":"{}",
                "Sample.txt":"",
                "nested":{"report.LOG":"", "Public.Log":""}
            }),
        );
        let rules = "sample.TXT\n*.log\n!PUBLIC.log\n";
        fs::write(tmp.path().join(name), rules).unwrap();
        let files = modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap();
        assert_eq!(files, ["package.json", "nested/Public.Log"]);
    }
}

// npm/cli 7acc3775 ignore-walk v9.0.0 onReadIgnoreFile sets nocase
// for Unicode literals as well as ASCII, including later negations.
#[test]
fn ignore_files_match_reversible_unicode_case_pairs() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({});
    materialize(
        tmp.path(),
        &serde_json::json!({
            "package.json":"{}","Жfile.js":"","sub":{"жfile.js":""},
            "src":{"РаннеЕ.ts":""}
        }),
    );
    let rules = tmp.path().join(".npmignore");
    fs::write(&rules, "жfile.js\nsrc/раннее.ts\n").unwrap();
    let list = || modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap();
    assert_eq!(list(), ["package.json"]);
    fs::write(&rules, "*.js\n!жfile.js\nsrc/раннее.ts\n").unwrap();
    assert_eq!(list(), ["sub/жfile.js", "Жfile.js", "package.json"]);
}

// npm/cli 7acc3775 ignore-walk v9.0.0 onReadIgnoreFile sets nocase.
// Minimatch's /i equates all BMP units with the same uppercase form.
#[test]
fn ignore_rules_cover_final_sigma_micro_sign_and_titlecase() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({});
    materialize(
        tmp.path(),
        &serde_json::json!({
            "package.json":"{}", "ς-one.js":"", "μ-two.js":"", "ǅ-three.js":""
        }),
    );
    let rules = tmp.path().join(".npmignore");
    let list = || modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap();
    fs::write(&rules, "σ-*.js\nµ-*.js\nǆ-three.js\n").unwrap();
    assert_eq!(list(), ["package.json"]);
    fs::write(&rules, "*.js\n!Σ-one.js\n").unwrap();
    assert_eq!(list(), ["ς-one.js", "package.json"]);
}

// npm/cli 7acc3775 ignore-walk v9.0.0 uses minimatch for every
// rule. '?' consumes a UTF-16 unit, including inside a negated rule.
#[test]
fn ignore_questions_match_utf16_units_relative_to_each_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({});
    materialize(
        tmp.path(),
        &serde_json::json!({
            "package.json":"{}","中.js":"","😀.js":"",
            "src":{"日.js":"","😀.js":""}
        }),
    );
    let rules = tmp.path().join(".npmignore");
    let list = || modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap();
    for rule in ["?.js", "[!a-z].js", "[a-z].js\n?.js"] {
        fs::write(&rules, rule).unwrap();
        assert_eq!(list(), ["😀.js", "src/😀.js", "package.json"]);
    }
    let commented = "# 説明\n\u{feff}??.js\n";
    for rule in ["??.js\n", "*.js\n!?.js\n", commented, "[!a-z]?.js"] {
        fs::write(&rules, rule).unwrap();
        let files = list();
        assert_eq!(files.len(), 3);
        assert!(files.iter().any(|f| f == "中.js"));
        assert!(files.iter().any(|f| f == "src/日.js"));
    }

    // A nested rule must apply to the relative name in its own directory
    // and override the parent only for that subtree.
    let child = tmp.path().join("src/.npmignore");
    for (rule, excluded) in [("?.js", "中.js"), ("??.js", "😀.js")] {
        fs::write(&rules, rule).unwrap();
        fs::write(&child, format!("!{rule}")).unwrap();
        let files = list();
        assert_eq!(files.len(), 4);
        assert!(files.iter().any(|f| f == "src/日.js"));
        assert!(files.iter().any(|f| f == "src/😀.js"));
        assert!(!files.iter().any(|f| f == excluded));
    }
}

// npm/npm-packlist v11.3.0 injects globalIgnoreRules into ignore-walk
// before local ignores, using the same minimatch wildcard semantics.
#[test]
fn global_ignore_wildcards_use_the_same_units_as_local_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("pkg");
    let global = tmp.path().join("global-ignore");
    materialize(
        &root,
        &serde_json::json!({"package.json":"{}", "中.js":"", "😀.js":""}),
    );
    fs::write(&global, "??.js\n").unwrap();
    let pkg = serde_json::json!({});
    let files = modpkg_npm_packlist::packlist_with_global(&root, &pkg, Some(&global)).unwrap();
    assert_eq!(files, ["中.js", "package.json"]);
}

// npm/cli 7acc3775 ignore-walk onReadIgnoreFile and Minimatch.parseNegate.
#[test]
fn ignore_rule_negation_toggles_for_each_leading_bang() {
    for name in [".npmignore", ".gitignore"] {
        let tmp = tempfile::tempdir().unwrap();
        materialize(
            tmp.path(),
            &serde_json::json!({
                "package.json":"{}", "keep.log":"", "other.log":"", "#literal":"",
                "skip.txt":"", "visible.txt":"", "tmp":{"inside.txt":""}
            }),
        );
        let rules = "*.log\n!!!keep.log\n!!skip.txt\n!!!!tmp\n!!#literal\n";
        fs::write(tmp.path().join(name), rules).unwrap();
        let files = modpkg_npm_packlist::packlist(tmp.path(), &serde_json::json!({})).unwrap();
        assert_eq!(files, ["package.json", "keep.log", "visible.txt"]);
    }
}

// npm/cli 7acc3775 npm-packlist/node_modules/ignore-walk/lib/index.js
// onReadIgnoreFile uses minimatch's default slashSplit in both directions.
#[test]
fn ignore_rules_collapse_repeated_separators_before_matching() {
    for name in [".npmignore", ".gitignore"] {
        let tmp = tempfile::tempdir().unwrap();
        materialize(
            tmp.path(),
            &serde_json::json!({
                "package.json": "{}",
                "lib": {"a.js": "", "b.js": "", "other": {"c.js": ""}},
                "other": {"lib": {"a.js": ""}}
            }),
        );
        let rules = "/lib///**//*.js\n!lib//b.js\n";
        fs::write(tmp.path().join(name), rules).unwrap();
        let files = modpkg_npm_packlist::packlist(tmp.path(), &serde_json::json!({})).unwrap();
        assert_eq!(files, ["other/lib/a.js", "lib/b.js", "package.json"]);
    }
}

// npm/cli 7acc3775 npm-packlist/node_modules/ignore-walk/lib/index.js
// uses minimatch levelOneOptimize before testing matchBase and anchors.
#[test]
fn ignore_rules_fold_ordinary_parent_segments_without_traversing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}", "a.js":"",
            "src":{"a.js":"", "nested":{"b.js":""}}
        }),
    );
    for (rule, mut expected) in [
        ("absent/../a.js", vec!["src/nested/b.js"]),
        ("/absent/../a.js", vec!["src/a.js", "src/nested/b.js"]),
        ("src/nested/../a.js", vec!["a.js", "src/nested/b.js"]),
        ("*.js\n!foo/../a.js", vec!["a.js", "src/a.js"]),
    ] {
        fs::write(root.join(".npmignore"), rule).unwrap();
        let files = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
        expected.push("package.json");
        assert_eq!(files, expected, "{rule}");
    }
}

// npm/cli 7acc3775 ignore-walk onReadIgnoreFile and minimatch parseClass.
#[test]
fn ignore_rules_drop_reversed_ranges_without_losing_other_members() {
    for name in [".npmignore", ".gitignore"] {
        let tmp = tempfile::tempdir().unwrap();
        materialize(
            tmp.path(),
            &serde_json::json!({
                "package.json": "{}", "a.txt": "", "b.txt": "", "z.txt": "",
                "x.txt": "", "y.txt": "", "dir": {"a.txt": ""}
            }),
        );
        let path = tmp.path().join(name);
        let pkg = serde_json::json!({});
        let files = || modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap();
        fs::write(&path, "[z-a].txt\n[!z-a].txt\n[x-yz-a].txt\n").unwrap();
        let expected = ["package.json", "a.txt", "dir/a.txt", "b.txt", "z.txt"];
        assert_eq!(files(), expected);
        fs::write(&path, "*.txt\n![z-ab].txt\n").unwrap();
        assert_eq!(files(), ["package.json", "b.txt"]);
    }
}

// npm/cli 7acc3775 npm-packlist/node_modules/ignore-walk/lib/index.js
// uses JavaScript whitespace before Minimatch compilation.
#[test]
fn ignore_patterns_strip_a_bom_but_not_next_line() {
    for name in [".npmignore", ".gitignore"] {
        let tmp = tempfile::tempdir().unwrap();
        let pkg = serde_json::json!({});
        materialize(
            tmp.path(),
            &serde_json::json!({
                "package.json":"{}",
                "a.txt":"","b.txt":"","c.txt":"","d.txt":"","e.txt":""
            }),
        );
        let rules = "\u{feff}a.txt\n\u{feff}  b.txt \u{feff}\n\u{85}c.txt\n*.tmp\n\u{feff}#d.txt\n";
        fs::write(tmp.path().join(name), rules).unwrap();
        let files = modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap();
        assert_eq!(files, ["package.json", "c.txt", "d.txt", "e.txt"]);

        let rules = "*.txt\n\u{feff}!a.txt\n\u{feff} !b.txt \u{feff}\n\u{85}!c.txt\n";
        fs::write(tmp.path().join(name), rules).unwrap();
        let files = modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap();
        assert_eq!(files, ["package.json", "a.txt", "b.txt"]);
    }
}

fn fixtures(select: impl Fn(&str) -> bool) {
    let rows: Vec<Value> = serde_json::from_str(include_str!("fixtures/packlist.json")).unwrap();
    let mut failures = Vec::new();
    let mut cases = 0;
    for row in rows {
        let test = row["test"].as_str().unwrap();
        if !select(test) {
            continue;
        }
        cases += 1;
        let tmp = tempfile::tempdir().unwrap();
        materialize(tmp.path(), &row["files"]);
        let root = tmp.path().join(row["base"].as_str().unwrap_or_default());
        let pkg = serde_json::from_slice(&fs::read(root.join("package.json")).unwrap())
            .unwrap_or_default();
        let prefix = row["workspaces"].is_array().then_some(tmp.path());
        let workspaces: Vec<_> = row["workspaces"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| tmp.path().canonicalize().unwrap().join(v.as_str().unwrap()))
            .collect();
        let mut paths = packlist_report(&root, &pkg, None, prefix, &workspaces)
            .unwrap_or_else(|e| panic!("{test}: {e}"))
            .files;
        if row["sorted"] == true {
            paths.sort()
        }
        let expected = &row["expected"];
        if *expected != serde_json::json!(paths) {
            failures.push(format!("{test}: got {paths:?}, expected {expected}"));
        }
    }
    assert!(cases > 0);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn bundle_fixtures() {
    fixtures(|t| t.starts_with("bundle") && !t.starts_with("bundled-workspace."));
}
#[test]
fn ignore_fixtures() {
    fixtures(|t| {
        !t.starts_with("bundle")
            && !t.starts_with("symlink.")
            && !t.starts_with("workspace.")
            && !t.starts_with("package-json")
    });
}
#[test]
fn package_files() {
    fixtures(|t| t.starts_with("package-json"));
}
// npm/npm-packlist v11.3.0 test/workspace.js and PackWalker
// additionalDefaults. The package files list can opt a member back in.
#[test]
fn workspace_defaults_ignore_case_without_an_ignore_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let members = [root.join("packages/WIDGET")];
    for explicit in [false, true] {
        let mut pkg = serde_json::json!({});
        if explicit {
            pkg["files"] = serde_json::json!(["packages/widget"]);
        }
        materialize(
            &root,
            &serde_json::json!({
                "package.json":pkg.to_string(),
                "packages":{"widget":{"a.txt":""},"other":{"b.txt":""}}
            }),
        );
        let report = packlist_report(&root, &pkg, None, Some(&root), &members).unwrap();
        let expected = if explicit {
            "packages/widget/a.txt"
        } else {
            "packages/other/b.txt"
        };
        assert_eq!(report.files, ["package.json", expected]);
    }
}

// npm/npm-packlist v11.3.0 test/workspace.js "packing a workspace
// root does not include children", extended to ignore-walk matchBase.
#[test]
fn single_component_workspace_rules_match_nested_basenames() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    materialize(
        &root,
        &serde_json::json!({
            "package.json":"{}",
            "widget":{"c.txt":""},
            "packages":{"widget":{"a.txt":""},"other":{"b.txt":"","widget":""}},
            "deep":{"packages":{"other":{"d.txt":""}}}
        }),
    );
    let pkg = serde_json::json!({});
    let members = [root.join("widget"), root.join("packages/other")];
    let report = packlist_report(&root, &pkg, None, Some(&root), &members).unwrap();
    assert_eq!(report.files, ["package.json", "deep/packages/other/d.txt"]);
}

#[test]
fn workspace_ignores() {
    fixtures(|t| t.starts_with("workspace."));
}
#[cfg(unix)]
#[test]
fn workspace_links() {
    fixtures(|t| t.starts_with("bundled-workspace.") || t.starts_with("symlink."));
}

#[test]
fn no_options() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({"name":"test"});
    fs::write(tmp.path().join("package.json"), pkg.to_string()).unwrap();
    assert_eq!(
        modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap(),
        ["package.json"]
    );
}

// npm/cli 7acc3775 npm-packlist and ignore-walk apply directory
// rules from the nearest ancestor without leaking them into siblings.
#[test]
fn nested_ignore_rules_end_at_their_directory_boundary() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}", ".npmignore":"*.tmp\n", "z.js":"",
            "a":{".npmignore":"*.js\n", "x.js":"", "y.tmp":"",
                "sub":{".npmignore":"!x.js\n", "x.js":""}},
            "b":{"x.js":"", "y.tmp":"", "sub":{"x.js":""}},
            "c":{"y.tmp":""}
        }),
    );
    let mut files = modpkg_npm_packlist::packlist(root, &serde_json::json!({})).unwrap();
    files.sort();
    let expected = ["a/sub/x.js", "b/sub/x.js", "b/x.js", "package.json", "z.js"];
    assert_eq!(files, expected);
}

#[test]
fn global_directory_and_missing_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("pkg");
    let global = tmp.path().join("global-ignore");
    let pkg = serde_json::json!({"name":"c","version":"1.0.0","files":["lib"]});
    materialize(
        &root,
        &serde_json::json!({
            "package.json":pkg.to_string(),
            "lib":{"index.js":"","inside.iml":"","nested":{"deep.iml":""}},
            "index.js":""
        }),
    );
    let missing =
        modpkg_npm_packlist::packlist_with_global(&root, &Value::Null, Some(&global)).unwrap();
    assert!(missing.iter().any(|s| s == "index.js"));
    fs::write(&global, "*.iml\n").unwrap();
    let mut files = modpkg_npm_packlist::packlist_with_global(&root, &pkg, Some(&global)).unwrap();
    files.sort();
    assert_eq!(
        files,
        [
            "lib/index.js",
            "lib/inside.iml",
            "lib/nested/deep.iml",
            "package.json"
        ]
    );
}

#[test]
fn gitignore_fallback_warning() {
    for (npmignore, files) in [(false, false), (true, false), (false, true)] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut pkg = serde_json::json!({"name":"test-package","version":"1.0.0"});
        if files {
            pkg["files"] = serde_json::json!(["index.js"])
        }
        materialize(
            root,
            &serde_json::json!({
                "package.json":pkg.to_string(),
                "index.js":"","secret.txt":""
            }),
        );
        if npmignore {
            materialize(
                root,
                &serde_json::json!({".npmignore":"secret.txt","subdir":{".gitignore":"*.log","lib.js":"","debug.log":""}}),
            );
        } else {
            fs::write(root.join(".gitignore"), "secret.txt").unwrap();
        }
        let report = packlist_report(root, &pkg, None, None, &[]).unwrap();
        assert!(
            !report
                .files
                .iter()
                .any(|s| s == "secret.txt" || s == "subdir/debug.log")
        );
        if files || npmignore {
            assert!(report.warnings.is_empty());
        } else {
            assert_eq!(report.warnings.len(), 1);
            assert_eq!(report.warnings[0].0, "gitignore-fallback");
        }
    }
}

// npm/npm-packlist v11.3.0, root .npmignore has precedence even
// when empty. Only the active root .gitignore triggers a warning.
#[test]
fn fallback_warnings_track_the_selected_root_ignore_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({});
    materialize(
        root,
        &serde_json::json!({
            "package.json":"{}", "a.js":"", ".gitignore":"*.js", ".npmignore":"",
            "sub":{".gitignore":"*.js", "nested.js":""}
        }),
    );
    let report = packlist_report(root, &pkg, None, None, &[]).unwrap();
    assert_eq!(report.files, ["a.js", "package.json"]);
    assert!(report.warnings.is_empty());

    fs::remove_file(root.join(".npmignore")).unwrap();
    let report = packlist_report(root, &pkg, None, None, &[]).unwrap();
    assert_eq!(report.files, ["package.json"]);
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(report.warnings[0].0, "gitignore-fallback");
}

#[test]
fn project_only_patch_exclusions() {
    for (dir, files) in [("patches", true), ("src", false)] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let patch = format!("{dir}/abbrev@2.0.0.patch");
        let mut pkg = serde_json::json!({"name":"p","version":"1.0.0","patchedDependencies":{"abbrev@2.0.0":patch}});
        if files {
            pkg["files"] = serde_json::json!(["lib", "patches"])
        }
        materialize(
            root,
            &serde_json::json!({"package.json":pkg.to_string(),(dir):{"abbrev@2.0.0.patch":""}}),
        );
        let source = if files { "lib" } else { "src" };
        materialize(root, &serde_json::json!({(source):{"index.js":""}}));
        let report = packlist_report(root, &pkg, None, None, &[]).unwrap();
        assert_eq!(
            report.files,
            [format!("{source}/index.js"), "package.json".into()]
        );
        if files {
            assert_eq!(report.warnings.len(), 1);
            assert_eq!(report.warnings[0].0, "patched-dependencies");
            assert!(
                report.warnings[0]
                    .1
                    .contains(&format!("excluding \"{patch}\""))
            );
        }
    }
}

// npm/npm-packlist v11.3.0 test/patched-dependencies.js "a patch file
// in a shared dir is dropped without dropping the rest of the dir".
// Extend Object.values coverage to array-shaped declarations.
#[test]
fn array_patch_paths_keep_siblings_and_skip_non_strings() {
    for explicit in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let mut pkg = serde_json::json!({
            "name":"p", "version":"1.0.0",
            "patchedDependencies":[null, 5, "../out.patch", "./src/a.patch", "src\\b.patch"]
        });
        if explicit {
            pkg["files"] = serde_json::json!(["src"]);
        }
        materialize(
            tmp.path(),
            &serde_json::json!({
                "package.json":pkg.to_string(),
                "src":{"a.patch":"", "b.patch":"", "index.js":""}
            }),
        );
        let report = packlist_report(tmp.path(), &pkg, None, None, &[]).unwrap();
        assert_eq!(report.files, ["src/index.js", "package.json"]);
        assert_eq!(report.warnings.len(), if explicit { 2 } else { 0 });
        for (kind, _) in report.warnings {
            assert_eq!(kind, "patched-dependencies");
        }
    }
}

// npm/npm-packlist v11.3.0 lib/index.js processPackage and
// test/patched-dependencies.js "a dedicated patch dir is dropped even
// when listed in files". Compare both direct and directory expansions.
#[test]
fn patch_warnings_follow_positive_rules_in_declaration_order() {
    for (files, expected) in [
        (serde_json::json!(["src", "!src/a.patch"]), vec!["a", "a"]),
        (
            serde_json::json!(["src/a.patch", "src/deep/b.patch"]),
            vec!["deep/b", "a", "a"],
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let pkg = serde_json::json!({
            "name":"p", "version":"1.0.0", "files":files,
            "patchedDependencies":{
                "b@1":"src/deep/b.patch","a@1":"src/a.patch","a@2":"src/a.patch"
            }
        });
        materialize(
            tmp.path(),
            &serde_json::json!({
                "package.json":pkg.to_string(),
                "src":{"a.patch":"", "deep":{"b.patch":""}}
            }),
        );
        let report = packlist_report(tmp.path(), &pkg, None, None, &[]).unwrap();
        assert_eq!(report.files, ["package.json"]);
        assert_eq!(report.warnings.len(), expected.len());
        for ((kind, text), name) in report.warnings.iter().zip(expected) {
            assert_eq!(*kind, "patched-dependencies");
            assert!(text.starts_with(&format!("excluding \"src/{name}.patch\"")));
        }
    }
}

// npm/npm-packlist v11.3.0 test/patched-dependencies.js, with package
// names that Object.values enumerates before ordinary string properties.
#[test]
fn patch_warnings_visit_numeric_package_names_first() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({
        "files": ["src"],
        "patchedDependencies": {
            "z": "src/z", "10": "src/ten", "01": "src/zero-one", "2": "src/two"
        }
    });
    materialize(
        tmp.path(),
        &serde_json::json!({"package.json":pkg.to_string(), "src":{"keep":""}}),
    );
    let report = packlist_report(tmp.path(), &pkg, None, None, &[]).unwrap();
    let expected = ["two", "ten", "z", "zero-one"];
    assert_eq!(report.warnings.len(), expected.len());
    for ((kind, text), name) in report.warnings.iter().zip(expected) {
        assert_eq!(*kind, "patched-dependencies");
        assert!(text.starts_with(&format!("excluding \"src/{name}\"")));
    }
}

// npm/npm-packlist v11.3.0 test/patched-dependencies.js, "a dedicated patch dir
// is dropped even when listed in files". processPackage checks parentGlob.
#[test]
fn a_selected_patch_directory_warns_even_if_the_patch_is_missing() {
    let cases = [
        ("src", 1),
        ("src*", 1),
        ("src/lost.patch", 0),
        ("missing", 0),
    ];
    for (pattern, expected) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let pkg = serde_json::json!({
            "files":[pattern],
            "patchedDependencies":{"a@1":"src/lost.patch","b@1":"missing/lost.patch"}
        });
        materialize(
            tmp.path(),
            &serde_json::json!({"package.json":pkg.to_string(),"src":{}}),
        );
        let report = packlist_report(tmp.path(), &pkg, None, None, &[]).unwrap();
        assert_eq!(report.files, ["package.json"]);
        assert_eq!(report.warnings.len(), expected, "{pattern}");
        if let Some((kind, message)) = report.warnings.first() {
            assert_eq!(*kind, "patched-dependencies");
            assert!(message.starts_with("excluding \"src/lost.patch\""));
        }
    }
}

// npm-packlist v11.3.0 processPackage expands files before default ignores.
#[test]
fn an_explicit_patch_warns_even_when_ignored_by_default() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({
        "files":["fix.orig"],
        "patchedDependencies":{"a@1":"fix.orig"}
    });
    materialize(
        tmp.path(),
        &serde_json::json!({"package.json":pkg.to_string(),"fix.orig":""}),
    );
    let report = packlist_report(tmp.path(), &pkg, None, None, &[]).unwrap();
    assert_eq!(report.files, ["package.json"]);
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(report.warnings[0].0, "patched-dependencies");
}

// npm-packlist v11.3.0 processPackage injects patch paths as strict
// ignore-walk rules. The exclusion is case-insensitive, unlike warnings.
#[test]
fn strict_patch_exclusions_ignore_case() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({
        "files":["patches/one.PATCH","patches/two.patch","patches/ς.patch"],
        "patchedDependencies":{"a@1":"patches/One.patch","b@1":"patches/Σ.patch"}
    });
    materialize(
        tmp.path(),
        &serde_json::json!({
            "package.json":pkg.to_string(),
            "patches":{"one.PATCH":"", "two.patch":"", "ς.patch":""}
        }),
    );
    let report = packlist_report(tmp.path(), &pkg, None, None, &[]).unwrap();
    assert_eq!(report.files, ["package.json", "patches/two.patch"]);
    assert!(report.warnings.is_empty());
}

// npm/npm-packlist v11.3.0 test/patched-dependencies.js "malformed,
// absolute, and escaping patch paths are skipped safely". processPackage
// strips one leading slash before matching package-relative files.
#[test]
fn malformed_patch_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({"name":"p","version":"1.0.0","patchedDependencies":{
        "bad@1.0.0":{"not":"a string"},"abs@1.0.0":"/etc/passwd.patch",
        "esc@1.0.0":"../evil.patch","abbrev@2.0.0":"patches/abbrev@2.0.0.patch",
        "root":"\\two.patch","unc":"//etc/other.patch"
    }});
    materialize(
        tmp.path(),
        &serde_json::json!({
            "package.json":pkg.to_string(),"index.js":"","two.patch":"",
            "patches":{"abbrev@2.0.0.patch":""},"etc":{"passwd.patch":"","other.patch":""}
        }),
    );
    assert_eq!(
        modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap(),
        ["index.js", "package.json", "etc/other.patch"]
    );
}

#[test]
fn bundled_patch_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({"name":"p","version":"1.0.0","dependencies":{"dep":"1.0.0"},"bundleDependencies":["dep"]});
    let dep = serde_json::json!({"name":"dep","version":"1.0.0","patchedDependencies":{"x@1.0.0":"patches/x@1.0.0.patch"}});
    materialize(
        tmp.path(),
        &serde_json::json!({"package.json":pkg.to_string(),"index.js":"","node_modules":{"dep":{"package.json":dep.to_string(),"index.js":"","patches":{"x@1.0.0.patch":""}}}}),
    );
    let files = modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap();
    assert!(
        files
            .iter()
            .any(|s| s == "node_modules/dep/patches/x@1.0.0.patch")
    );
}

#[cfg(unix)]
#[test]
fn skip_non_regular_files() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({"name":"root","version":"1.0.0","main":"index.js","files":["lib","device"]});
    materialize(
        tmp.path(),
        &serde_json::json!({"package.json":pkg.to_string(),"index.js":"","lib":{}}),
    );
    // POSIX FIFOs are neither files, directories nor symlinks. The TAP
    // fixtures mock stat for both the direct and nested match instead.
    assert!(
        std::process::Command::new("mkfifo")
            .current_dir(tmp.path())
            .args(["lib/socket", "device"])
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(
        modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap(),
        ["index.js", "package.json"]
    );
}

#[cfg(unix)]
#[test]
fn skip_star_names() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({"name":"test-package","version":"3.1.4","main":"elf.js"});
    materialize(
        tmp.path(),
        &serde_json::json!({"package.json":pkg.to_string(),"elf.js":"","made*of*stars":"",".npmignore":".npmignore\ndummy\npackage.json","dummy":"",".npmrc":"","build":{"config.gypi":"","npm-debug.log":""},"deps":{"foo":{"config":{"config.gypi":"","made*of*stars":""}}},".git":{"gitstub":""},"node_modules":{"history":{"README.md":""}}}),
    );
    assert_eq!(
        modpkg_npm_packlist::packlist(tmp.path(), &pkg).unwrap(),
        ["deps/foo/config/config.gypi", "elf.js", "package.json"]
    );
}
