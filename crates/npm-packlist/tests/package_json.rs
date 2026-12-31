//! Scenarios translated from npm/npm-packlist v11.3.0 test/package-json-*.js.
use modpkg_npm_packlist::packlist;
use serde_json::{Value, json};
use std::fs;

fn fixture(manifest: Value, files: &[&str], ignores: &[(&str, &str)]) -> Vec<String> {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    for (path, content) in files
        .iter()
        .map(|s| (*s, ""))
        .chain(ignores.iter().copied())
    {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    packlist(dir, &manifest).unwrap()
}

#[test]
fn directory_glob() {
    for pattern in [
        "folder",
        "folder/",
        "./folder/",
        "folder/**",
        "folder/**/*",
        "folder/*",
    ] {
        let got = fixture(
            json!({"files":[pattern]}),
            &[
                "folder/one/file",
                "folder/two/file",
                "folder1/one/file",
                "folder1/two/file",
            ],
            &[],
        );
        assert_eq!(
            got,
            ["folder/one/file", "folder/two/file", "package.json"],
            "{pattern}"
        );
    }
    assert_eq!(
        fixture(
            json!({"files":["dist/*"]}),
            &["dist/top.js", "dist/sub/deep.js"],
            &[]
        ),
        ["dist/sub/deep.js", "dist/top.js", "package.json"]
    );
    assert_eq!(
        fixture(json!({"files":["./","/","a.js"]}), &["a.js", "b.js"], &[]),
        ["a.js", "package.json"]
    );
    assert_eq!(
        fixture(json!({"files":["["]}), &["b.js"], &[]),
        ["package.json"]
    );
}

#[test]
fn directory_patterns_and_negation() {
    // npm/cli#7514
    let mut got = fixture(
        json!({"name":"cli-7514","version":"1.0.0","files":["dist-*"]}),
        &["dist-cjs/index.js", "dist-es/index.js", "dist-other.js"],
        &[],
    );
    got.sort();
    assert_eq!(
        got,
        [
            "dist-cjs/index.js",
            "dist-es/index.js",
            "dist-other.js",
            "package.json"
        ]
    );
    // npm-packlist#152
    let mut got = fixture(
        json!({"name":"pl-152","version":"1.0.0","files":["lib/","!lib/test/"]}),
        &[
            "lib/main.js",
            "lib/foo.js",
            "lib/utils/foo-util.js",
            "lib/test/main_test.js",
            "lib/test/foo_test.js",
            "lib/test/utils/foo-util_test.js",
        ],
        &[],
    );
    got.sort();
    assert_eq!(
        got,
        [
            "lib/foo.js",
            "lib/main.js",
            "lib/utils/foo-util.js",
            "package.json"
        ]
    );
}

#[test]
fn files_wildcard_strict_defaults() {
    assert_eq!(
        fixture(
            json!({"files":["**/*"]}),
            &[
                ".git/HEAD",
                ".git/config",
                ".npmrc",
                "node_modules/foo/package.json",
                "node_modules/foo/index.js",
                "src/index.js",
                "src/.hidden.js",
                "README.md"
            ],
            &[]
        ),
        [
            "src/.hidden.js",
            "src/index.js",
            "package.json",
            "README.md"
        ]
    );
    assert_eq!(
        fixture(
            json!({"files":["lib",".npm-extension.mjs",".npm-extension.cjs"]}),
            &[".npm-extension.mjs", ".npm-extension.cjs", "lib/index.js"],
            &[]
        ),
        ["lib/index.js", "package.json"]
    );
}

#[test]
fn nested_ignore() {
    for pattern in ["lib", "lib/*.js"] {
        assert_eq!(
            fixture(
                json!({"files":[pattern]}),
                &[
                    "lib/one.js",
                    "lib/two.js",
                    "lib/tre.js",
                    "lib/for.js",
                    "lib/.DS_Store"
                ],
                &[("lib/.npmignore", "two.js")]
            ),
            ["lib/for.js", "lib/one.js", "lib/tre.js", "package.json"]
        );
    }
    assert_eq!(
        fixture(
            json!({"files":["lib/sub/*.js","lib/.npmignore"]}),
            &[
                "lib/sub/one.js",
                "lib/sub/two.js",
                "lib/sub/tre.js",
                "lib/sub/for.js",
                "lib/.DS_Store"
            ],
            &[("lib/.npmignore", "two.js")]
        ),
        [
            "lib/sub/for.js",
            "lib/sub/one.js",
            "lib/sub/tre.js",
            "package.json"
        ]
    );
    assert_eq!(
        fixture(
            json!({"files":["lib","!lib/one"]}),
            &["lib/one", "lib/two", "lib/tre", "lib/for", "lib/.DS_Store"],
            &[("lib/.npmignore", "two")]
        ),
        ["lib/for", "lib/tre", "package.json"]
    );
}

#[test]
fn cannot_exclude_package_json_or_readme() {
    assert_eq!(
        fixture(
            json!({"files":[".npmignore","!package.json"]}),
            &[],
            &[(".npmignore", "package.json")]
        ),
        [".npmignore", "package.json"]
    );
    assert_eq!(
        fixture(
            json!({"files":[".npmignore","!readme.md"]}),
            &[
                "readme.md",
                "license.md",
                "history.md",
                "changes.md",
                "changelog.xyz",
                "notice.md"
            ],
            &[(".npmignore", "readme.md\nlicense.md\nhistory.md\n*.xyz")]
        ),
        [".npmignore", "package.json", "license.md", "readme.md"]
    );
}

#[test]
fn main_browser_and_bin() {
    let files = ["__bin", "__bin_bar", "__bin_foo", "lib/elf.js", "dummy"];
    assert_eq!(
        fixture(
            json!({"name":"test-package","version":"1.6.2","bin":"__bin","files":["lib"]}),
            &files,
            &[]
        ),
        ["__bin", "lib/elf.js", "package.json"]
    );
    assert_eq!(
        fixture(
            json!({"name":"test-package","version":"1.6.2","bin":{"bar":"__bin_bar","foo":"__bin_foo"},"files":["lib"]}),
            &files,
            &[]
        ),
        ["__bin_bar", "__bin_foo", "lib/elf.js", "package.json"]
    );
    assert_eq!(
        fixture(
            json!({"name":"test-package","version":"3.1.4","main":"__main.js","browser":"browser.js","files":["elf.js","deps/foo/config/config.gypi"]}),
            &[
                "elf.js",
                "__main.js",
                "browser.js",
                ".npmrc",
                "dummy",
                "build/config.gypi",
                "build/npm-debug.log",
                "deps/foo/config/config.gypi",
                ".git/gitstub",
                "node_modules/history/README.md"
            ],
            &[(".npmignore", "!.npmignore\n!dummy\npackage.json")]
        ),
        [
            "deps/foo/config/config.gypi",
            "__main.js",
            "browser.js",
            "elf.js",
            "package.json"
        ]
    );
}

#[test]
fn nested_lock_and_core() {
    assert_eq!(
        fixture(
            json!({"name":"test-package","version":"1.2.3"}),
            &[
                "package-lock.json",
                "yarn.lock",
                "bun.lockb",
                "bun.lock",
                "lib/core",
                "lib/package-lock.json",
                "lib/yarn.lock",
                "lib/bun.lockb",
                "lib/bun.lock",
                "core/include-me.txt"
            ],
            &[]
        ),
        [
            "lib/core",
            "lib/package-lock.json",
            "package.json",
            "lib/bun.lock",
            "lib/yarn.lock",
            "lib/bun.lockb",
            "core/include-me.txt"
        ]
    );
}

#[test]
fn anonymous_string_bin_cannot_override_files_but_an_explicit_bin_can() {
    let files = ["tool.js", "lib/index.js"];
    for (bin, expected) in [
        (json!("tool.js"), vec!["lib/index.js", "package.json"]),
        (
            json!({"tool":"tool.js"}),
            vec!["lib/index.js", "tool.js", "package.json"],
        ),
    ] {
        let packed = fixture(
            json!({"version":"1.0.0","bin":bin,"files":["lib"]}),
            &files,
            &[],
        );
        assert_eq!(packed, expected);
    }
}

// npm-packlist v11.3.0 expands the files array with dot:true before its
// ordinary inclusion/exclusion pass. A selected directory includes children.
#[test]
fn files_groups_expand_without_adopting_workspace_dot_rules() {
    let paths = [
        "src/a.js",
        "src/b.js",
        "src/c.js",
        "src/.a.js",
        "src/.c.js",
        "src/a.ts",
        "src/b.tx",
        "src/a/index",
        "src/b/index",
    ];
    let cases: &[(&[&str], &[&str])] = &[
        (&["src/@(a|b).js"], &["src/a.js", "src/b.js"]),
        (&["src/@(.a|b).js"], &["src/.a.js", "src/b.js"]),
        (
            &["src/*.@(js|ts)"],
            &[
                "src/.a.js",
                "src/.c.js",
                "src/a.js",
                "src/a.ts",
                "src/b.js",
                "src/c.js",
            ],
        ),
        (&["src/@(a|b).js", "!src/b.js"], &["src/a.js"]),
        (&["src/@(a|b)"], &["src/a/index", "src/b/index"]),
        (&["src/{a,b}.js"], &["src/a.js", "src/b.js"]),
    ];
    for &(rules, expected) in cases {
        let mut actual = fixture(json!({"files":rules}), &paths, &[]);
        actual.sort();
        let mut want = vec!["package.json"];
        want.extend_from_slice(expected);
        want.sort();
        assert_eq!(actual, want, "{rules:?}");
    }

    let paths = [
        "src/prefix.js",
        "src/prefix-a.js",
        "src/prefix-b.js",
        "src/prefix-c.js",
        "src/.js",
        "src/a.js",
        "src/b.js",
        "src/plain.js",
        "src/alternate-plain.js",
        "src/other-plain.js",
    ];
    let cases: &[(&str, &[&str])] = &[
        (
            "src/prefix?(-a|-b).js",
            &["src/prefix.js", "src/prefix-a.js", "src/prefix-b.js"],
        ),
        ("src/@(a|).js", &["src/.js", "src/a.js"]),
        (
            "src/{,alternate-}plain.js",
            &["src/alternate-plain.js", "src/plain.js"],
        ),
    ];
    for &(rule, expected) in cases {
        let mut actual = fixture(json!({"files":[rule]}), &paths, &[]);
        actual.sort();
        let mut want = vec!["package.json"];
        want.extend_from_slice(expected);
        want.sort();
        assert_eq!(actual, want, "{rule}");
    }
}
