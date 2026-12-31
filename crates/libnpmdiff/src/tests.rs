//! Translated from workspaces/libnpmdiff/test/format-diff.js and
//! should-print-patch.js. Expected output is from the pinned TAP snapshots.
use super::{
    Options,
    format_diff::{binary, format},
    untar::{File, Source},
};
const OLD: &str = "\"use strict\"\nmodule.exports = \"foo\"\n";
const NEW: &str = "\"use strict\"\nmodule.exports = \"foobar\"\n";

fn source(version: &str, files: &[(&str, &str, &str)]) -> Source {
    let mut source = Source {
        version: version.into(),
        ..Default::default()
    };
    for &(name, mode, data) in files {
        source.files.push(name.into());
        source.refs.insert(
            name.into(),
            File {
                mode: mode.into(),
                data: data.into(),
            },
        );
    }
    source
}
fn check(case: &str, a: &Source, b: &Source, opts: Options) {
    let snapshots: serde_json::Value =
        serde_json::from_str(include_str!("../tests/fixtures/format-diff.json")).unwrap();
    assert_eq!(format(a, b, &opts), snapshots[case], "{case}");
}

// Intentional difference from npm/cli 7acc3775 workspaces/libnpmdiff/lib/
// untar.js and format-diff.js. Neither kind of file should lose a byte
// change when the two replacement strings compare equal.
#[test]
fn distinct_invalid_utf8_payloads_remain_visible_without_a_text_hunk() {
    let opts = Options {
        name_only: true,
        ..Options::default()
    };
    for name in ["file.png", "file.txt"] {
        let input = |byte| {
            let mut item = source("1.0.0", &[(name, "100644", "")]);
            item.refs.get_mut(name).unwrap().data.push(byte);
            item
        };
        let a = input(0xfe);
        let b = input(0xff);
        assert_eq!(format(&a, &a, &opts), "");
        assert_eq!(format(&a, &b, &opts), name);
        let patch = format(&a, &b, &Options::default());
        assert!(patch.starts_with(&format!("diff --git a/{name} b/{name}\n")));
        assert!(!patch.contains("@@"));
    }
}

#[test]
fn filename_extensions() {
    for name in [
        "LICENSE",
        ".gitignore",
        "foo.md",
        "./bar.txt",
        "/a/b/c/bar.html",
    ] {
        assert!(!binary(name));
    }
    for name in ["foo.exe", "./foo.jpg", "/a/b/c/bar.bin"] {
        assert!(binary(name));
        let a = source("1.0.0", &[(name, "100644", OLD)]);
        let b = source("2.0.0", &[(name, "100644", NEW)]);
        assert!(!format(&a, &b, &Default::default()).contains("@@"));
        assert!(
            format(
                &a,
                &b,
                &Options {
                    text: true,
                    ..Default::default()
                }
            )
            .contains("@@")
        );
    }
}

#[test]
fn executable_mode_changes() {
    let a = source("1.0.0", &[("foo.js", "100644", OLD)]);
    let b = source("2.0.0", &[("foo.js", "100755", OLD)]);
    check("changed file mode", &a, &b, Options::default());
    check("added file", &source("1.0.0", &[]), &b, Options::default());
    let empty = source("1.0.0", &[("foo.jpg", "", "")]);
    assert_eq!(format(&empty, &empty, &Options::default()), "");
}

#[test]
fn output_options() {
    let a = source("1.0.0", &[("foo.js", "100644", OLD)]);
    let b = source("2.0.0", &[("foo.js", "100644", NEW)]);
    check(
        "colored output",
        &a,
        &b,
        Options {
            color: true,
            ..Default::default()
        },
    );
    check(
        "respect --tag-version-prefix option",
        &a,
        &b,
        Options {
            tag_prefix: "b".into(),
            ..Default::default()
        },
    );
    check(
        "noPrefix",
        &a,
        &b,
        Options {
            src_prefix: String::new(),
            dst_prefix: String::new(),
            ..Default::default()
        },
    );
}

// npm/cli 7acc3775 workspaces/libnpmdiff/test/format-diff.js
// "colored output" combined with "noPrefix" and "binary file".
#[test]
fn colored_equal_paths_count_the_jsdiff_index_in_the_header() {
    let render = |name: &str, prefix: &str| {
        let a = source("1", &[(name, "100644", "old\n")]);
        let b = source("2", &[(name, "100644", "new\n")]);
        let opts = Options {
            src_prefix: prefix.into(),
            dst_prefix: prefix.into(),
            color: true,
            ..Default::default()
        };
        format(&a, &b, &opts)
    };
    for prefix in ["", "same/"] {
        let patch = render("demo.js", prefix);
        let path = format!("{prefix}demo.js");
        assert!(patch.contains(&format!("\x1b[34mIndex: {path}\x1b[39m\n")));
        assert!(patch.contains(&format!("\x1b[34m--- {path}\x1b[39m\n")));
        assert!(patch.contains(&format!("\x1b[32m+++ {path}\x1b[39m\n")));
    }
    let binary = render("file.png", "");
    assert!(!binary.contains("Index: "));
    assert!(binary.ends_with("\x1b[34m+++ file.png\x1b[39m"));
}

// npm/cli 7acc3775 workspaces/libnpmdiff/lib/format-diff.js
// "colored output" uses multiline JavaScript regexes for the body.
#[test]
fn colored_body_honors_unicode_separators_and_complete_hunk_markers() {
    let render = |left: &str, right: &str| {
        let a = source("1", &[("a.js", "100644", left)]);
        let b = source("2", &[("a.js", "100644", right)]);
        let opts = Options {
            color: true,
            ..Default::default()
        };
        format(&a, &b, &opts)
    };
    let patch = render("old\u{2028}line\n", "new\u{2029}+more\n");
    assert!(patch.ends_with(concat!(
        "\x1b[31m-old\x1b[39m\u{2028}line\n",
        "\x1b[32m+new\x1b[39m\u{2029}\x1b[32m+more\x1b[39m",
    )));
    let patch = render("old\r@@ real @@ tail\n", "new\r@@bad\n");
    assert!(patch.ends_with(concat!(
        "\x1b[31m-old\x1b[39m\r\x1b[36m@@ real @@\x1b[39m tail\n",
        "\x1b[32m+new\x1b[39m\r@@bad",
    )));
}

// npm/cli 7acc3775 workspaces/libnpmdiff/lib/format-diff.js
// splits on multiline anchors before selecting the blue header lines.
#[test]
fn filename_separators_count_toward_the_colored_header() {
    let opts = Options {
        color: true,
        ..Default::default()
    };
    for (sep, ext) in [('\u{2028}', "js"), ('\u{2029}', "jpg")] {
        let name = format!("a{sep}b.{ext}");
        let a = source("1", &[(&name, "100644", "old\n")]);
        let b = source("2", &[(&name, "100644", "new\n")]);
        let patch = format(&a, &b, &opts);
        let header = format!("\x1b[34mdiff --git a/{name} b/{name}\x1b[39m\n");
        assert!(patch.starts_with(&header));
        assert!(patch.contains(&format!("\x1b[31m--- a/a\x1b[39m{sep}b.{ext}\n")));
        assert!(patch.contains(&format!("\x1b[32m+++ b/a\x1b[39m{sep}b.{ext}")));
    }
}

#[test]
fn custom_context_and_whitespace() {
    let a = source(
        "1.0.0",
        &[(
            "foo.js",
            "100644",
            "\"use strict\"\nconst a = \"a\"\nconst b = \"b\"\nconst c = \"c\"\nmodule.exports = () => a+\nb+\nc\n",
        )],
    );
    let b = source(
        "2.0.0",
        &[(
            "foo.js",
            "100644",
            "\"use strict\"\nconst a = \"a\"\n  const b = \"b\"\n  const c = \"c\"\n  const d = \"d\"\nmodule.exports = () => a+\nb+\nc+\nd\n",
        )],
    );
    check(
        "diff options",
        &a,
        &b,
        Options {
            src_prefix: "before/".into(),
            dst_prefix: "after/".into(),
            unified: 1,
            ignore_space: true,
            ..Default::default()
        },
    );
    check(
        "diffUnified=0",
        &a,
        &b,
        Options {
            unified: 0,
            ..Default::default()
        },
    );
}

// npm/cli 7acc3775 workspaces/libnpmdiff/test/format-diff.js
// "format simple diff" and "respect --tag-version-prefix option".
#[test]
fn patch_tabs_are_removed_once_before_lf_and_missing_newline_markers() {
    let opts = Options {
        tag_prefix: String::new(),
        ..Default::default()
    };
    let render = |left: &str, right: &str| {
        let a = source("1.0.0", &[("demo.js", "100644", left)]);
        let b = source("2.0.0", &[("demo.js", "100644", right)]);
        format(&a, &b, &opts)
    };
    let patch = render("old\t\nkeep\t\t\nend\n", "new\t\nkeep\t\t\nend\n");
    assert!(patch.contains("\nindex v1.0.0..v2.0.0 100644\n"));
    assert!(patch.ends_with("\n-old\n+new\n keep\t\n end"));
    let patch = render("old\t\r\nend\n", "new\t\r\nend\n");
    assert!(patch.ends_with("\n-old\t\r\n+new\t\r\n end"));
    let patch = render("old\t", "new\t");
    let missing = "\\ No newline at end of file";
    assert!(patch.ends_with(&format!("\n-old\n{missing}\n+new\n{missing}")));
}

// npm/cli 7acc3775 workspaces/libnpmdiff/test/format-diff.js
// "diff options" and "using --name-only option" use JS trimming.
#[test]
fn diff_whitespace_rules_preserve_next_line_and_strip_bom() {
    let opts = Options {
        ignore_space: true,
        ..Default::default()
    };
    let a = source("1", &[("demo.js", "100644", "x\n")]);
    let b = source("2", &[("demo.js", "100644", "\u{feff}x\n")]);
    assert!(format(&a, &b, &opts).ends_with("+++ b/demo.js"));
    let b = source("2", &[("demo.js", "100644", "\u{85}x\n")]);
    assert!(format(&a, &b, &opts).ends_with("\n-x\n+\u{85}x"));

    let opts = Options {
        name_only: true,
        ..Default::default()
    };
    let b = source("2", &[("\u{feff}demo.js\u{85}", "100644", "x")]);
    assert_eq!(format(&source("1", &[]), &b, &opts), "demo.js\u{85}");
}

#[test]
fn multiple_files() {
    let bar = (
        "lib/bar.js",
        "100644",
        "\"use strict\"\nmodule.exports = \"bar\"\n",
    );
    let a = source(
        "1.0.0",
        &[
            ("foo.js", "100644", OLD),
            bar,
            (
                "lib/utils.js",
                "100644",
                "\"use strict\"\nconst bar = require(\"./bar.js\")\nmodule.exports = () => bar\n",
            ),
        ],
    );
    let b = source(
        "1.1.1",
        &[
            ("foo.js", "100644", NEW),
            bar,
            (
                "lib/utils.js",
                "100644",
                "\"use strict\"\nconst bar = require(\"./bar.js\")\nmodule.exports =\n  () => bar + \"util\"\n",
            ),
        ],
    );
    check("format multiple files patch", &a, &b, Options::default());
    check(
        "using --name-only option",
        &a,
        &b,
        Options {
            name_only: true,
            ..Default::default()
        },
    );
}

// Rebuild the two upstream tar fixtures from their entry names. The tests
// inspect only LICENSE and lib/utils/b.js; the other file payloads are
// reduced so the 300 KiB fixture lockfile need not be vendored.
fn archive(root: &std::path::Path, files: &[(&str, &str)]) {
    use flate2::{Compression, write::GzEncoder};
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for &(name, text) in files {
        let mut header = tar::Header::new_gnu();
        header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        header.set_size(text.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append(&header, text.as_bytes()).unwrap();
    }
    std::fs::write(
        root.join("fixture.tgz"),
        tar.into_inner().unwrap().finish().unwrap(),
    )
    .unwrap();
}

fn check_files(root: &std::path::Path, filters: &[&str], expected: &[&str]) -> Source {
    let source = crate::untar::read(
        "./fixture.tgz",
        root,
        &filters.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
    )
    .unwrap();
    assert_eq!(source.files, expected);
    assert_eq!(source.refs.len(), expected.len());
    for &name in expected {
        assert!(!source.refs[name].data.is_empty());
    }
    source
}

#[test]
fn simple_tarball_with_filters() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let license = include_str!("../tests/fixtures/LICENSE.simple-output");
    archive(
        root,
        &[
            ("package/LICENSE", license),
            ("package/index.js", "main"),
            ("package/package.json", r#"{"version":"2.2.1"}"#),
            ("package/README.md", "readme"),
        ],
    );
    let all = check_files(
        root,
        &[],
        &["LICENSE", "index.js", "package.json", "README.md"],
    );
    assert_eq!(all.refs["LICENSE"].data, license.as_bytes());
    assert_eq!(all.version, "2.2.1");
    check_files(
        root,
        &["./LICENSE", "missing-file", "README.md"],
        &["LICENSE", "README.md"],
    );
    check_files(root, &["non-matching-pattern"], &[]);
}

// npm/cli 7acc3775 workspaces/libnpmdiff/test/untar.js "filter files
// using glob expressions" and "match files by simple folder name".
#[test]
fn archive_filters_see_the_prefix_and_respect_minimatch_dot_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    archive(
        root,
        &[
            ("package/package.json", "{}"),
            ("package/lib/config.js", "a"),
            ("package/lib/.hidden.js", "b"),
            ("package/lib/utils/x.js", "c"),
            ("package/.eslintrc", "d"),
        ],
    );
    let scripts = ["lib/config.js", "lib/utils/x.js"];
    for filter in ["*.js", "lib/**/*.js", "package/lib/**/*.js"] {
        check_files(root, &[filter], &scripts);
    }
    let folder = ["lib/config.js", "lib/.hidden.js", "lib/utils/x.js"];
    check_files(root, &["package/lib"], &folder);
    check_files(root, &["lib/"], &folder);
    for filter in ["lib/config.js/", "package/lib/*.js/", "lib/**/", "lib/*/"] {
        check_files(root, &[filter], &[]);
    }
    check_files(root, &["package/lib/*.js"], &["lib/config.js"]);
    check_files(root, &["lib/**/!(config|test).*"], &["lib/utils/x.js"]);
    check_files(root, &["lib/**/!(x|test).js*"], &["lib/config.js"]);
    check_files(root, &["lib/**/!(x).@(js|ts)"], &["lib/config.js"]);
    // npm/cli 7acc3775 workspaces/libnpmdiff/lib/untar.js constructs
    // {package/,} before minimatch coalesces slashes. folderMatch does not.
    for filter in ["/lib/*.js", "//lib/config.js", r"\lib\*.js"] {
        check_files(root, &[filter], &["lib/config.js"]);
    }
    check_files(root, &["/lib"], &[]);
    check_files(root, &["/package/lib/*.js"], &[]);
    // minimatch reduces parent segments after collapsing slash runs.
    // The independent folderMatch prefix still compares the raw filter.
    for filter in ["a/../lib/*.js", "lib//gone//../*.js", "*/../lib/*.js"] {
        check_files(root, &[filter], &["lib/config.js"]);
    }
    check_files(root, &["gone/../lib/**"], &scripts);
    // npm/cli 7acc3775 workspaces/libnpmdiff/lib/untar.js selects
    // matchBase on the raw wildcard prefix, then minimatch folds parents.
    for filter in ["*/../*.js", "*//gone/../../*.js"] {
        check_files(root, &[filter], &scripts);
    }
    for filter in ["gone/../*.js", "*/../*.js/", "**/../*.js"] {
        check_files(root, &[filter], &[]);
    }
    check_files(root, &["missing/../lib"], &[]);
    // npm/cli 7acc3775 libnpmdiff/lib/untar.js expands {package/,}
    // before minimatch levelOneOptimize cancels parent components.
    check_files(root, &["../package/lib/*.js"], &["lib/config.js"]);
    check_files(root, &["gone/../../package/lib/**"], &scripts);
    check_files(root, &["*/../../*.js"], &scripts);
    check_files(root, &["../../package/lib/*.js"], &[]);
    check_files(root, &["../package/lib"], &[]);
    check_files(root, &["{tmp/../lib,other}/*.js"], &["lib/config.js"]);
    check_files(root, &["*{.none,/../*.js}"], &scripts);
    // minimatch checks matchBase after expanding the brace alternatives.
    check_files(root, &["*{.js,/x.js}"], &scripts);
    // npm/cli 7acc3775 libnpmdiff/lib/untar.js matchBase applies
    // independently even when another brace arm contains a globstar.
    check_files(root, &["*{.js,/missing/**}"], &scripts);
    check_files(root, &["*.{js,src/**}"], &scripts);
    check_files(root, &["*{.css,/missing/**}"], &[]);
    check_files(root, &["*{.none,/lib/**}"], &scripts);
    check_files(root, &["*{.none,/lib/**/config.js}"], &["lib/config.js"]);
    check_files(root, &["*{.none,/lib/**/.hidden.js}"], &["lib/.hidden.js"]);
    check_files(root, &["*{.js,/x}.js"], &[]);
    let mixed = ["package.json", "lib/config.js", "lib/utils/x.js"];
    check_files(root, &["*{.js,/x,.json}"], &mixed);
    check_files(root, &["*{.js,/missing/**,.json}"], &mixed);
    check_files(root, &[r"lib\\utils"], &["lib/utils/x.js"]);
    check_files(root, &["lib//utils/*"], &["lib/utils/x.js"]);
    check_files(root, &["lib/.*.js"], &["lib/.hidden.js"]);
    check_files(root, &[".eslintrc"], &[]);
    check_files(root, &["./.eslintrc"], &[".eslintrc"]);
}

#[test]
fn nested_tarball_and_globs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    archive(
        root,
        &[
            ("./lib/index.js", "a"),
            ("./lib/utils/b.js", "module.exports = 'b'\n"),
            ("./package-lock.json", "{}"),
            ("./package.json", r#"{"version":"1.0.0"}"#),
            ("./test/index.js", "c"),
            ("./test/utils/b.js", "d"),
        ],
    );
    check_files(root, &["/lib/*.js"], &[]);
    let all = check_files(
        root,
        &[],
        &[
            "lib/index.js",
            "lib/utils/b.js",
            "package-lock.json",
            "package.json",
            "test/index.js",
            "test/utils/b.js",
        ],
    );
    assert_eq!(all.refs["lib/utils/b.js"].data, b"module.exports = 'b'\n");
    check_files(
        root,
        &["./lib/**", "*-lock.json", "test\\*"],
        &[
            "lib/index.js",
            "lib/utils/b.js",
            "package-lock.json",
            "test/index.js",
        ],
    );
    check_files(
        root,
        &["*.js"],
        &[
            "lib/index.js",
            "lib/utils/b.js",
            "test/index.js",
            "test/utils/b.js",
        ],
    );
    check_files(root, &["index.js"], &[]);
    check_files(root, &["lib"], &["lib/index.js", "lib/utils/b.js"]);
    check_files(root, &["./test/"], &["test/index.js", "test/utils/b.js"]);
}

// npm/cli 7acc3775 workspaces/libnpmdiff/test/untar.js "untar simple
// package". node-tar reads a single tar stream across gzip members.
#[test]
fn diff_reads_split_headers_and_bodies_and_checks_the_last_trailer() {
    use flate2::{Compression, read::GzDecoder, write::GzEncoder};
    use std::io::{Read, Write};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let files = [("package/package.json", "{}"), ("package/a.js", "hello")];
    archive(root, &files);
    let path = root.join("fixture.tgz");
    let mut raw = Vec::new();
    let file = std::fs::File::open(&path).unwrap();
    GzDecoder::new(file).read_to_end(&mut raw).unwrap();
    let gzip = std::fs::read(&path).unwrap();
    for input in [raw.as_slice(), gzip.as_slice()] {
        for capacity in 1..=4 {
            let reader = std::io::BufReader::with_capacity(capacity, input);
            let source = crate::archive::read_from(reader, |_| true).unwrap();
            assert_eq!(source.refs["a.js"].data, b"hello");
        }
    }
    for split in [13, 1024, 1538, raw.len()] {
        let mut bytes = Vec::new();
        for part in [&raw[..split], &raw[split..]] {
            let mut member = GzEncoder::new(&mut bytes, Compression::fast());
            member.write_all(part).unwrap();
            member.finish().unwrap();
        }
        bytes.extend_from_slice(&[0, 0]);
        std::fs::write(&path, &bytes).unwrap();
        let source = check_files(root, &[], &["package.json", "a.js"]);
        assert_eq!(source.refs["a.js"].data, b"hello");
        bytes.truncate(bytes.len() - 5);
        std::fs::write(&path, bytes).unwrap();
        assert!(crate::untar::read("./fixture.tgz", root, &[]).is_err());
    }
}

// npm/cli 7acc3775 workspaces/libnpmdiff/lib/index.js calls pacote.manifest
// before untar. A nearby gzip failure overrides an invalid initial header.
#[test]
fn diff_retains_gzip_errors_after_a_bad_first_header() {
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
    gzip.write_all(&b"not a tarball".repeat(60)).unwrap();
    let data = gzip.finish().unwrap();
    let error = |bytes: &[u8]| {
        std::fs::write(root.join("bad.tgz"), bytes).unwrap();
        let Err(error) = crate::untar::read("./bad.tgz", root, &[]) else {
            panic!("invalid archive passed inspection");
        };
        error
    };
    assert_eq!(error(&[]), "ENODATA: Cache input stream was empty");
    for end in 1..4 {
        assert_eq!(error(&data[..end]), "ETAR: unrecognized archive");
    }
    assert!(error(&data[..4]).starts_with("Z_BUF_ERROR: "));
    assert_eq!(error(&data), "ETAR: unrecognized archive");
    for size in [0, 511, 512, 1024] {
        let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
        gzip.write_all(&vec![0; size]).unwrap();
        let empty = gzip.finish().unwrap();
        assert_eq!(error(&empty), "ETAR: unrecognized archive");
    }
    let end = data.len();
    for (offset, reason) in [(8, "incorrect data check"), (4, "incorrect length check")] {
        let mut broken = data.clone();
        broken[end - offset] ^= 1;
        assert_eq!(error(&broken), format!("Z_DATA_ERROR: {reason}"));
    }
    assert!(error(&data[..end - 1]).starts_with("Z_BUF_ERROR: "));
}

// npm/cli 7acc3775 workspaces/libnpmdiff/lib/index.js reads metadata
// through pacote.manifest independently of untar.js and its file filters.
#[test]
fn archived_manifest_decoding_does_not_rewrite_the_diff_input() {
    let read = |data: &[u8], include: bool| {
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, "package/package.json", data)
            .unwrap();
        let bytes = tar.into_inner().unwrap();
        crate::archive::read_from(bytes.as_slice(), |_| include)
    };
    let data = b"\xef\xbb\xbf{\"name\":\"demo\",\"version\":\"1.0.0\",\"description\":\"\xff\"}";
    let source = read(data, true).unwrap();
    assert_eq!(source.name.as_deref(), Some("demo"));
    assert_eq!(source.version, "1.0.0");
    assert_eq!(source.refs["package.json"].data, data);
    let filtered = read(data, false).unwrap();
    assert!(filtered.files.is_empty());
    assert_eq!(filtered.version, "1.0.0");
    assert!(read(b"\xef\xbb\xbf\xef\xbb\xbf{}", true).is_err());
}

// npm/cli 7acc3775 workspaces/libnpmdiff/lib/untar.js and
// node_modules/pacote/lib/file.js manifest() read the last member.
#[test]
fn replaced_manifests_are_not_parsed_before_the_last_member() {
    let path = "package/package.json";
    let valid = br#"{"name":"demo","version":"1.2.3"}"#;
    let invalid = b"not json";
    let repaired = archive_with_flags(&[(path, b'0', invalid), (path, b'0', valid)]);
    let broken = archive_with_flags(&[(path, b'0', valid), (path, b'0', invalid)]);
    for include in [true, false] {
        let source = crate::archive::read_from(repaired.as_slice(), |_| include).unwrap();
        assert_eq!(source.version, "1.2.3");
        if include {
            assert_eq!(source.files, ["package.json"]);
            assert_eq!(source.refs["package.json"].data, valid);
        } else {
            assert!(source.files.is_empty());
        }
        let error = crate::archive::read_from(broken.as_slice(), |_| include)
            .map_err(crate::archive::diagnostic)
            .err()
            .unwrap();
        assert!(error.starts_with("EJSONPARSE: Invalid package.json:"));
    }
}

// npm/cli 7acc3775 workspaces/libnpmdiff/test/untar.js "untar package
// with folders", extended to node-tar's legacy and contiguous types.
#[test]
fn diff_filters_non_file_headers_independently_of_manifest_loading() {
    use tar::EntryType::Regular;
    let contiguous = tar::EntryType::new(b'7');
    for kind in [Regular, contiguous] {
        let mut tar = tar::Builder::new(Vec::new());
        for (name, flag, body) in [
            ("package/package.json", kind, r#"{"version":"1.0.0"}"#),
            ("package/docs/", Regular, ""),
            ("package/skipped", contiguous, "extra"),
            ("package/keep", Regular, "found"),
        ] {
            let mut header = tar::Header::new_ustar();
            header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
            header.set_entry_type(flag);
            header.set_mode(0o644);
            header.set_size(body.len() as u64);
            header.set_cksum();
            tar.append(&header, body.as_bytes()).unwrap();
        }
        let bytes = tar.into_inner().unwrap();
        let source = crate::archive::read_from(bytes.as_slice(), |_| true).unwrap();
        assert_eq!(source.version, "1.0.0");
        if kind.is_file() {
            assert_eq!(source.files, ["package.json", "keep"]);
        } else {
            assert_eq!(source.files, ["keep"]);
        }
        assert_eq!(source.refs["keep"].data, b"found");
    }
}

// npm/cli 7acc3775 workspaces/libnpmdiff/lib/untar.js entry.type ===
// 'File'. node-tar read-entry.js ignores unknown types too, even
// nonprintable flags. Their data must still be consumed in full.
#[test]
fn non_file_payloads_do_not_hide_later_diff_members() {
    let mut tar = tar::Builder::new(Vec::new());
    for flag in *b"Z346ADIMV 89\x7f\xff" {
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(tar::EntryType::new(flag));
        header.set_size(5);
        header.set_mode(0o644);
        tar.append_data(&mut header, "package/skipped", &b"extra"[..])
            .unwrap();
    }
    let mut header = tar::Header::new_ustar();
    header.set_size(2);
    header.set_mode(0o644);
    tar.append_data(&mut header, "package/package.json", &b"{}"[..])
        .unwrap();
    let bytes = tar.into_inner().unwrap();
    let source = crate::archive::read_from(bytes.as_slice(), |_| true).unwrap();
    assert_eq!(source.files, ["package.json"]);
    assert_eq!(source.refs["package.json"].data, b"{}");
    assert!(crate::archive::read_from(&bytes[..514], |_| true).is_err());
}

fn archive_with_flags(entries: &[(&str, u8, &[u8])]) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    for &(name, flag, data) in entries {
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(tar::EntryType::new(flag));
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        // Preserve literal trailing slashes and invalid components.
        header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        header.set_cksum();
        tar.append(&header, data).unwrap();
    }
    tar.into_inner().unwrap()
}

// npm/cli 7acc3775 libnpmdiff untar.js calls node-tar with automatic
// compression detection. One raw Zstandard block contains the tar.
#[test]
fn diff_reads_zstd_tarballs_even_with_a_split_signature() {
    let body = br#"{"version":"1.2.3"}"#;
    let tar = archive_with_flags(&[("package/package.json", b'0', body)]);
    let mut frame = vec![0x28, 0xb5, 0x2f, 0xfd, 0xa0];
    let size = u32::try_from(tar.len()).unwrap();
    frame.extend(size.to_le_bytes());
    frame.extend_from_slice(&((size << 3) | 1).to_le_bytes()[..3]);
    frame.extend(tar);
    let reader = std::io::BufReader::with_capacity(1, frame.as_slice());
    let source = crate::archive::read_from(reader, |_| true).unwrap();
    assert_eq!(source.version, "1.2.3");
    assert_eq!(source.refs["package.json"].data, body);
    // Node v24.24.0 src/node_zlib.cc finishes each adjacent frame.
    frame.extend(modpkg_pacote::zstd::MAGIC);
    let result = crate::archive::read_from(frame.as_slice(), |_| true);
    let error = result.err().unwrap();
    assert_eq!(modpkg_pacote::archive_error_code(&error), "Z_BUF_ERROR");
}

// npm/cli 7acc3775 node-tar header.js maps regular names ending in
// slash to Directory, so untar.js never includes their declared bodies.
#[test]
fn legacy_directory_payloads_do_not_hide_later_diff_files() {
    for flag in *b"05" {
        let bytes = archive_with_flags(&[
            ("package/package.json", b'0', b"{}"),
            ("package/index.js", b'0', b"keep"),
            ("package/index.js/", flag, b"skip"),
            ("package/dist/", flag, &[b'x'; 513]),
            ("package/dist/tool.js", b'0', b"tool"),
        ]);
        let source = crate::archive::read_from(bytes.as_slice(), |_| true).unwrap();
        assert_eq!(source.files, ["package.json", "index.js", "dist/tool.js"]);
        assert_eq!(source.refs["index.js"].data, b"keep");
        assert_eq!(source.refs["dist/tool.js"].data, b"tool");
    }
    let bad = archive_with_flags(&[
        ("package/package.json", b'0', b"{}"),
        ("package/../dist/", b'0', b"skip"),
    ]);
    assert!(crate::archive::read_from(bad.as_slice(), |_| true).is_err());
}

// npm/cli 7acc3775 node-tar parse.js rejects empty paths without
// clearing EX. Empty metadata bodies, by contrast, do not set a path.
#[test]
fn empty_diff_paths_wait_for_a_new_metadata_name() {
    for (flag, body) in [
        (b'N', &b"\0"[..]),
        (b'X', &b"8 path=\n"[..]),
        (b'N', &[]),
        (b'X', &[]),
    ] {
        let bytes = archive_with_flags(&[
            ("package/package.json", b'0', b"{}"),
            ("package/header", flag, body),
            ("package/one", b'0', &[]),
            ("package/two", b'0', &[]),
            ("package/other", b'N', b"package/keep\0"),
            ("package/physical", b'0', b"changed"),
        ]);
        let source = crate::archive::read_from(bytes.as_slice(), |_| true).unwrap();
        if body.is_empty() {
            assert_eq!(source.files, ["package.json", "one", "two", "keep"]);
        } else {
            assert_eq!(source.files, ["package.json", "keep"]);
        }
        assert_eq!(source.refs["keep"].data, b"changed");
    }
}

// npm/cli 7acc3775 node-tar parse.js rejects an empty metadata path
// before dispatching to META or clearing EX on a vendor entry.
#[test]
fn unnamed_metadata_does_not_replace_or_consume_a_pending_diff_name() {
    for (flag, body) in [
        (b'N', &b"package/other\0"[..]),
        (b'X', &b"22 path=package/other\n"[..]),
        (b'V', &[]),
        (b'Z', &[]),
    ] {
        let bytes = archive_with_flags(&[
            ("package/package.json", b'0', b"{}"),
            ("package/header", b'X', b"24 path=package/foo.txt\n"),
            ("", flag, body),
            ("package/physical", b'0', b"changed"),
        ]);
        let source = crate::archive::read_from(bytes.as_slice(), |_| true).unwrap();
        assert_eq!(source.files, ["package.json", "foo.txt"]);
        assert_eq!(source.refs["foo.txt"].data, b"changed");
    }
}

// npm/cli 7acc3775 node-tar parse.js validates linkpath before EX
// is cleared, so untar.js sees the next valid file under the PAX name.
#[test]
fn invalid_links_preserve_pending_diff_names() {
    for flag in *b"01234567VZ" {
        let mut tar = tar::Builder::new(Vec::new());
        for (name, kind, data) in [
            ("package/package.json", b'0', &b"{}"[..]),
            ("package/header", b'X', &b"24 path=package/foo.txt\n"[..]),
            ("package/middle", flag, &[]),
            ("package/physical", b'0', &b"changed"[..]),
        ] {
            let mut header = tar::Header::new_ustar();
            header.set_entry_type(tar::EntryType::new(kind));
            if name == "package/middle" && !matches!(flag, b'1' | b'2') {
                header.set_link_name("ordinary.js").unwrap();
            }
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            tar.append_data(&mut header, name, data).unwrap();
        }
        let bytes = tar.into_inner().unwrap();
        let source = crate::archive::read_from(bytes.as_slice(), |_| true).unwrap();
        assert_eq!(source.files, ["package.json", "foo.txt"]);
        assert_eq!(source.refs["foo.txt"].data, b"changed");
    }
}

// npm/cli 7acc3775 node-tar header.js only applies pending extensions
// to normalFsTypes. A volume header retains its own physical boundary.
#[test]
fn skipped_volume_consumes_old_pax_fields_without_resizing() {
    let pax = b"24 path=package/foo.txt\n10 size=7\n";
    let bytes = archive_with_flags(&[
        ("package/package.json", b'0', b"{}"),
        ("package/header", b'X', pax),
        ("package/volume", b'V', b"extra"),
        ("package/physical", b'0', b"changed"),
    ]);
    let source = crate::archive::read_from(bytes.as_slice(), |_| true).unwrap();
    assert_eq!(source.files, ["package.json", "physical"]);
    assert_eq!(source.refs["physical"].data, b"changed");
}

// npm/cli 7acc3775 workspaces/libnpmdiff/lib/untar.js filters and
// strips node-tar's effective path, including old GNU and PAX names.
#[test]
fn legacy_metadata_applies_to_one_diff_member_and_preserves_path_checks() {
    let read = |flag: u8, body: &[u8]| {
        let bytes = archive_with_flags(&[
            ("package/package.json", b'0', b"{}"),
            ("package/meta", flag, body),
            ("package/physical", b'0', b"changed"),
            ("package/next", b'0', b"next"),
        ]);
        crate::archive::read_from(bytes.as_slice(), |p| p != "package/physical")
    };
    for (flag, body) in [
        (b'N', &b"package/foo.txt\0extra"[..]),
        (b'X', &b"24 path=package/foo.txt\n10 size=7\n"[..]),
    ] {
        let source = read(flag, body).unwrap();
        assert_eq!(source.files, ["package.json", "foo.txt", "next"]);
        assert_eq!(source.refs["foo.txt"].data, b"changed");
    }
    assert!(read(b'N', b"package/../bad\0").is_err());
    assert!(read(b'X', b"10 size=8\n").is_err());
}

// npm/cli 7acc3775 workspaces/libnpmdiff/lib/untar.js uses the
// node-tar ReadEntry mode, including binary tar header fields.
#[test]
fn diff_formats_binary_modes_after_removing_file_type_bits() {
    for (mode, expected) in [
        (0_u64, "1000"),
        (0o755, "100755"),
        (0o100755, "100755"),
        (0o4755, "1004755"),
        ((1 << 32) | 0o755, "100755"),
        ((1 << 53) - 1, "1007777"),
    ] {
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_ustar();
        let field = &mut header.as_mut_bytes()[100..108];
        field.copy_from_slice(&mode.to_be_bytes());
        field[0] = 0x80;
        header.set_size(2);
        tar.append_data(&mut header, "package/package.json", &b"{}"[..])
            .unwrap();
        let bytes = tar.into_inner().unwrap();
        let source = crate::archive::read_from(bytes.as_slice(), |_| true).unwrap();
        assert_eq!(source.refs["package.json"].mode, expected);
    }
}

#[test]
fn archive_rejects_invalid_names_and_corrupt_trailers() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in [
        "package/../other",
        "package/dir\\name",
        "package/a\nb",
        "/absolute",
        "../other",
    ] {
        archive(root, &[("package/package.json", "{}"), (name, "x")]);
        assert!(crate::untar::read("./fixture.tgz", root, &[]).is_err());
    }
    archive(
        root,
        &[
            ("package/package.json", "{}"),
            ("package/x", "first"),
            ("package/x", "last"),
        ],
    );
    let source = check_files(root, &[], &["package.json", "x"]);
    assert_eq!(source.refs["x"].data, b"last");
    let path = root.join("fixture.tgz");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.truncate(bytes.len() - 5);
    std::fs::write(&path, bytes).unwrap();
    assert!(crate::untar::read("./fixture.tgz", root, &[]).is_err());
}

// npm/cli 7acc3775 workspaces/libnpmdiff/test/tarball.js
// "returns a tarball from node_modules" applies pacote's portable modes.
#[cfg(unix)]
#[test]
fn diff_preserves_portable_permissions_for_installed_and_local_inputs() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for dir in ["node_modules/demo", "local"] {
        let path = root.join(dir);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(
            path.join("package.json"),
            r#"{"name":"demo","version":"1.0.0","bin":{"tool":"tool.js"}}"#,
        )
        .unwrap();
        let files = [
            ("tool.js", 0o600, "100711"),
            ("private", 0o600, "100600"),
            ("group", 0o640, "100640"),
            ("exec", 0o744, "100744"),
            ("writable", 0o666, "100644"),
        ];
        for (name, mode, _) in files {
            let target = path.join(name);
            std::fs::write(&target, "demo").unwrap();
            std::fs::set_permissions(target, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        let source = crate::untar::read(&format!("./{dir}"), root, &[]).unwrap();
        for (name, _, expected) in files {
            assert_eq!(source.refs[name].mode, expected, "{dir}/{name}");
        }
    }
}

// npm/cli 7acc3775 workspaces/libnpmdiff/lib/tarball.js passes the
// normalized manifest to pacote's is-package-bin.js before tar prefixing.
#[test]
fn diff_bin_modes_use_the_unprefixed_tar_job_path() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for dir in ["node_modules/demo", "local"] {
        let path = root.join(dir);
        std::fs::create_dir_all(path.join("lib/bin")).unwrap();
        std::fs::create_dir(path.join("bin")).unwrap();
        let file = path.join("package.json");
        std::fs::write(
            &file,
            r#"{"name":"demo","version":"1.0.0","bin":{"tool":"lib/../bin/tool"}}"#,
        )
        .unwrap();
        for name in ["bin/tool", "lib/bin/tool"] {
            let target = path.join(name);
            std::fs::write(&target, "demo").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let permissions = std::fs::Permissions::from_mode(0o644);
                std::fs::set_permissions(target, permissions).unwrap();
            }
        }
        let spec = format!("./{dir}");
        let source = crate::untar::read(&spec, root, &[]).unwrap();
        assert_eq!(source.refs["bin/tool"].mode, "100644");
        assert_eq!(source.refs["lib/bin/tool"].mode, "100755");

        // PackageJson.normalize runs binDir before pacote selects modes.
        let dirs = r#"{"name":"demo","directories":{"bin":"bin"}}"#;
        std::fs::write(&file, dirs).unwrap();
        let source = crate::untar::read(&spec, root, &[]).unwrap();
        assert_eq!(source.refs["bin/tool"].mode, "100644");
        assert_eq!(source.refs["lib/bin/tool"].mode, "100755");
        assert_eq!(source.refs["package.json"].data, dirs.as_bytes());

        std::fs::write(&file, r#"{"name":"demo","bin":[1]}"#).unwrap();
        let Err(error) = crate::untar::read(&spec, root, &[]) else {
            panic!("expected invalid bin array to fail manifest loading");
        };
        assert!(error.contains(r#"The "path" argument must be of type string"#));
    }
}

// npm/cli 7acc3775 workspaces/libnpmdiff/lib/index.js, pacote/lib/{file,dir}.js.
// The open error refers to the actual input, not a temporary directory.
#[test]
fn local_diff_reports_the_requested_tarball_or_directory_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::create_dir(root.join("existing")).unwrap();
    std::fs::create_dir(root.join("folder.tgz")).unwrap();
    std::fs::create_dir_all(root.join("blocked/package.json")).unwrap();
    let failure = |spec: &str| {
        let Err(error) = crate::untar::read(spec, root, &[]) else {
            panic!("read invalid input {spec}");
        };
        error
    };
    for spec in ["./missing.tgz", "./absent", "./existing"] {
        let error = failure(spec);
        assert!(error.starts_with("ENOENT: "), "{error}");
        let target = if spec.ends_with(".tgz") {
            "missing.tgz"
        } else {
            "package.json"
        };
        assert!(error.ends_with(&format!("{target}'")), "{error}");
        assert!(error.contains("no such file or directory, open '"));
    }
    #[cfg(unix)]
    {
        std::fs::write(root.join("leaf"), "").unwrap();
        for spec in ["./leaf", "./leaf/sub.tgz"] {
            let error = failure(spec);
            assert!(error.starts_with("ENOTDIR: "), "{error}");
            assert!(error.contains("not a directory, open '"));
        }
    }
    for spec in ["./folder.tgz", "./blocked"] {
        let error = failure(spec);
        assert!(error.starts_with("EISDIR: "), "{error}");
        assert!(error.ends_with("illegal operation on a directory, read"));
    }
}

// npm/cli 7acc3775 pacote/lib/fetcher.js calls PackageJson.normalize.
// Its initial content check precedes the individual normalization steps.
#[test]
fn falsy_manifest_contents_fail_before_local_diff_filters() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for body in ["null", "false", "0", "-0", r#""""#] {
        std::fs::write(root.join("package.json"), body).unwrap();
        archive(root, &[("package/package.json", body)]);
        for spec in ["./", "./fixture.tgz"] {
            let Err(error) = crate::untar::read(spec, root, &["index.js".into()]) else {
                panic!("accepted {body} in {spec}");
            };
            assert_eq!(error, "Can not normalize without content");
        }
    }
}

// npm/cli 7acc3775 @npmcli/package-json/lib/read-package.js wraps
// json-parse-even-better-errors after stripping one leading BOM.
#[test]
fn blank_local_manifests_share_the_package_json_error_context() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (body, expected) in [("", "empty string"), ("\u{feff} \n", r#"" \n""#)] {
        std::fs::write(root.join("package.json"), body).unwrap();
        archive(root, &[("package/package.json", body)]);
        for spec in ["./", "./fixture.tgz"] {
            let Err(error) = crate::untar::read(spec, root, &["index.js".into()]) else {
                panic!("accepted a blank manifest in {spec}");
            };
            let detail = "JSONParseError: Unexpected end of JSON input while parsing";
            let message = format!("EJSONPARSE: Invalid package.json: {detail} {expected}");
            assert_eq!(error, message);
        }
    }
}

// npm/cli 7acc3775 workspaces/libnpmdiff/lib/index.js resolves both
// manifests via pacote before applying the untar.js filters.
#[test]
fn file_and_directory_manifests_validate_bin_arrays_before_filtering() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let invalid = r#"{"name":"demo","bin":[1]}"#;
    std::fs::write(root.join("package.json"), invalid).unwrap();
    archive(root, &[("package/package.json", invalid)]);
    for spec in ["./", "./fixture.tgz"] {
        let Err(error) = crate::untar::read(spec, root, &["index.js".into()]) else {
            panic!("accepted an invalid bin in {spec}");
        };
        assert!(error.starts_with("ERR_INVALID_ARG_TYPE: "));
        assert!(error.contains("Received type number (1)"));
    }

    // npm/cli 7acc3775 @npmcli/package-json/lib/normalize.js binDir
    // calls secureAndUnixifyPath only when no truthy bin overrides it.
    let invalid = r#"{"name":"demo","directories":{"bin":true}}"#;
    std::fs::write(root.join("package.json"), invalid).unwrap();
    archive(root, &[("package/package.json", invalid)]);
    for spec in ["./", "./fixture.tgz"] {
        let Err(error) = crate::untar::read(spec, root, &["index.js".into()]) else {
            panic!("accepted invalid directories.bin in {spec}");
        };
        assert_eq!(error, "ref.replace is not a function");
    }
    let valid = r#"{"name":"demo","bin":["./bin/demo"],"directories":{"bin":true}}"#;
    std::fs::write(root.join("package.json"), valid).unwrap();
    crate::untar::read("./", root, &["index.js".into()]).unwrap();
    archive(root, &[("package/package.json", valid)]);
    let source = check_files(root, &[], &["package.json"]);
    assert_eq!(source.refs["package.json"].data, valid.as_bytes());
}

#[test]
fn installed_files_include_executable_bin() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for dir in ["node_modules/a", "node_modules/@scope/a"] {
        let path = root.join(dir);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(
            path.join("package.json"),
            r#"{"name":"a","version":"1.0.0","bin":{"a":"index.js"}}"#,
        )
        .unwrap();
        std::fs::write(path.join("index.js"), "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let permissions = std::fs::Permissions::from_mode(0o644);
            std::fs::set_permissions(path.join("index.js"), permissions).unwrap();
        }
        let source = crate::untar::read(&format!("./{dir}"), root, &[]).unwrap();
        assert_eq!(source.files, ["index.js", "package.json"]);
        assert_eq!(source.refs["index.js"].mode, "100755");
    }
}

// npm/cli 7acc3775 workspaces/libnpmdiff/test/tarball.js
// "returns a tarball from node_modules", extended to generated files.
#[test]
fn installed_diff_lists_generated_files_in_tar_queue_order() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for dir in ["node_modules/demo", "workspace"] {
        let path = root.join(dir);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(
            path.join("package.json"),
            r#"{"name":"demo","version":"1.0.0","files":["index.js"]}"#,
        )
        .unwrap();
        for file in [
            "index.js",
            "generated.js",
            "lib/code.js",
            "dist/final.js",
            "dist/abc/f.js",
            "node_modules/unrelated/index.js",
        ] {
            let target = path.join(file);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, "demo").unwrap();
        }
    }
    let source = crate::untar::read("./node_modules/demo", root, &[]).unwrap();
    assert_eq!(
        source.files,
        [
            "generated.js",
            "index.js",
            "package.json",
            "dist/final.js",
            "lib/code.js",
            "dist/abc/f.js",
        ]
    );
    // "pkg not in a node_modules folder" is relative to opts.where.
    let modules = root.join("node_modules");
    let demo = modules.join("demo");
    let sibling = modules.join("other");
    std::fs::create_dir(&sibling).unwrap();
    for (cwd, spec) in [(&demo, "./"), (&modules, "./demo"), (&sibling, "../demo")] {
        let workspace = crate::untar::read(spec, cwd, &[]).unwrap();
        assert_eq!(workspace.files, ["index.js", "package.json"]);
    }
    let mut workspace = crate::untar::read("./workspace", root, &[]).unwrap();
    workspace.files.sort();
    assert_eq!(workspace.files, ["index.js", "package.json"]);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("../workspace", root.join("node_modules/link")).unwrap();
        let linked = crate::untar::read("./node_modules/link", root, &[]).unwrap();
        assert_eq!(linked.files, workspace.files);
    }
}

#[cfg(unix)]
#[test]
fn installed_in_linked_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::create_dir_all(root.join("packages/a/node_modules/b")).unwrap();
    std::fs::write(
        root.join("packages/a/node_modules/b/package.json"),
        r#"{"name":"b","version":"1.0.0"}"#,
    )
    .unwrap();
    std::fs::create_dir(root.join("node_modules")).unwrap();
    std::os::unix::fs::symlink("../packages/a", root.join("node_modules/a")).unwrap();
    for base in ["node_modules/a", "packages/a"] {
        let source = crate::untar::read(&format!("./{base}/node_modules/b"), root, &[]).unwrap();
        assert_eq!(source.files, ["package.json"]);
    }
}

#[test]
fn only_named_registry_specs_delegate_to_registry_transport() {
    use crate::{RegistryTarball, diff_with_registry};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    archive(
        root,
        &[(
            "package/package.json",
            r#"{"name":"abbrev","version":"1.0.0"}"#,
        )],
    );
    let run = |raw: &str| {
        let calls = std::cell::Cell::new(0);
        let result = diff_with_registry(
            &[raw.into(), "./fixture.tgz".into()],
            root,
            &Options::default(),
            |name, spec| {
                calls.set(calls.get() + 1);
                assert_eq!(name, "abbrev");
                assert_eq!(spec, "1.0.0");
                Ok(RegistryTarball {
                    version: "1.0.0".into(),
                    bytes: std::fs::read(root.join("fixture.tgz")).unwrap(),
                })
            },
        );
        (result, calls.get())
    };
    for raw in ["abbrev@1.0.0", "alias@npm:abbrev@1.0.0"] {
        let (result, calls) = run(raw);
        assert_eq!(result.unwrap(), "");
        assert_eq!(calls, 1);
    }
    for raw in ["https://example.com/foo.tgz", "", "@"] {
        let (result, calls) = run(raw);
        assert!(result.is_err());
        assert_eq!(calls, 0);
    }
    for pkg in [
        r#"{"name":"unrelated","version":"1.0.0"}"#,
        r#"{"name":"abbrev","version":"2.0.0"}"#,
        r#"{"name":"abbrev","version":["1.0.0"]}"#,
    ] {
        archive(root, &[("package/package.json", pkg)]);
        assert!(
            run("abbrev@1.0.0")
                .0
                .unwrap_err()
                .starts_with("EMANIFESTMISMATCH")
        );
    }
}

// npm/cli 7acc3775 workspaces/libnpmdiff/lib/index.js passes both
// manifest versions to format-diff.js for template interpolation.
#[test]
fn local_version_labels_match_javascript_for_directories_and_archives() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let after = source("2.0.0", &[]);
    for (raw, label) in [
        ("null", "null"),
        ("false", "false"),
        ("1e21", "1e+21"),
        (r#"["1.0.0"]"#, "1.0.0"),
        (r#"["1",2]"#, "1,2"),
        ("{}", "[object Object]"),
    ] {
        let pkg = format!(r#"{{"name":"demo","version":{raw}}}"#);
        std::fs::write(root.join("package.json"), &pkg).unwrap();
        archive(root, &[("package/package.json", &pkg)]);
        for spec in ["./", "./fixture.tgz"] {
            let before = crate::untar::read(spec, root, &["package.json".into()]).unwrap();
            let patch = format(&before, &after, &Options::default());
            let index = format!("index v{label}..v2.0.0 ");
            assert!(patch.contains(&index), "{patch}");
        }
    }
}

// npm/cli 7acc3775 workspaces/libnpmdiff/lib/tarball.js and npm/pacote
// v22.0.1 test/dir-patched-dependencies.js, preserving manifest formatting.
#[test]
fn diff_strips_project_patches_only_when_packing_a_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let fields = "{\r\n\t\"name\": \"demo\",\r\n\t\"bin\": \"./tool\"";
    let patches = r#""patchedDependencies": {"dep": "dep.patch"}"#;
    let raw = format!("{fields},\r\n\t{patches}\r\n}}\r\n");
    let stripped = format!("{fields}\r\n}}\r\n");
    for dir in ["project", "node_modules/demo"] {
        let path = root.join(dir);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("package.json"), &raw).unwrap();
        std::fs::write(path.join("dep.patch"), "local").unwrap();
        let source = crate::untar::read(&format!("./{dir}"), root, &[]).unwrap();
        let expected = if dir == "project" { &stripped } else { &raw };
        assert_eq!(source.refs["package.json"].data, expected.as_bytes());
        let original = std::fs::read(path.join("package.json")).unwrap();
        assert_eq!(original, raw.as_bytes());
        if dir == "project" {
            assert!(!source.refs.contains_key("dep.patch"));
        }
    }
    archive(root, &[("package/package.json", &raw)]);
    let source = crate::untar::read("./fixture.tgz", root, &[]).unwrap();
    assert_eq!(source.refs["package.json"].data, raw.as_bytes());
}

#[test]
fn outside_node_modules_uses_packlist_order() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let package = root.join("packages/a");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(
        package.join("package.json"),
        r#"{"name":"a","version":"1.0.0"}"#,
    )
    .unwrap();
    std::fs::write(package.join("prepare.js"), "").unwrap();
    let source = crate::untar::read("./packages/a", root, &[]).unwrap();
    assert_eq!(source.files, ["prepare.js", "package.json"]);
}
