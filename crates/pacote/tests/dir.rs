//! npm/pacote test/dir*.js. Inject a deterministic packlist and an isolated
//! prepare runner. Do not execute scripts from fixture package manifests.
use modpkg_pacote::dir::{DirFetcher, Options};
use serde_json::{Value, json};
use std::{cell::Cell, fs, io, path::Path};

fn package(raw: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("package.json"), raw).unwrap();
    tmp
}

fn files(root: &Path, _: &Value, _: Option<&Path>) -> io::Result<Vec<String>> {
    let mut paths = root
        .read_dir()?
        .map(|p| Ok(p?.file_name().into_string().unwrap()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    Ok(paths)
}

fn opts<'a>() -> Options<'a> {
    Options {
        packlist: Some(&files),
        ..Default::default()
    }
}

// npm/pacote v22.0.1 test/dir.js "dir with integrity" and
// lib/fetcher.js #istream merge the verified pin with the computed digest.
#[test]
fn directory_extraction_reports_the_verified_algorithms_once() {
    let tmp = package(r#"{"name":"demo","version":"1.0.0"}"#);
    let dir = tmp.path();
    let source = DirFetcher::open(dir, "file:demo", opts()).unwrap();
    let bytes = source.tarball().unwrap();
    let digest = |algo| modpkg_ssri::from_data(&bytes, algo).unwrap().to_string();
    let strong = digest("sha512");
    // npm/pacote v22.0.1 lib/file.js packument reads this.integrity
    // after tarball or extract, independently of the cached manifest.
    let pack = source.packument("latest").unwrap();
    assert_eq!(pack["versions"]["1.0.0"]["dist"]["integrity"], strong);
    assert!(source.manifest()["_integrity"].is_null());
    for algo in ["sha1", "sha256", "sha512"] {
        let pin = digest(algo);
        let options = Options {
            integrity: Some(&pin),
            ..opts()
        };
        let fetcher = DirFetcher::open(dir, "file:demo", options).unwrap();
        let dest = tempfile::tempdir().unwrap();
        let report = fetcher.extract(dest.path()).unwrap();
        let expected = if algo == "sha512" {
            strong.clone()
        } else {
            format!("{pin} {strong}")
        };
        assert_eq!(report["integrity"], expected);
        let pack = fetcher.packument("next").unwrap();
        assert_eq!(pack["versions"]["1.0.0"]["dist"]["integrity"], expected);
        assert_eq!(fetcher.manifest()["_integrity"], pin);
    }
}

// npm/pacote v22.0.1 test/dir.js "basic". DirFetcher uses fetchSpec
// for _resolved and for the simulated file: URL in each packument.
#[test]
fn directory_manifest_resolves_dot_segments_before_reading_package_json() {
    let tmp = package(r#"{"name":"demo","version":["one",null,2]}"#);
    let root = tmp.path();
    let url = format!("file:{}", root.display());
    for suffix in ["missing/..", "./", "a/b/../.."] {
        let dir = root.join(suffix);
        let source = DirFetcher::open(&dir, "file:demo", opts()).unwrap();
        assert_eq!(source.manifest()["_resolved"], json!(root));
        let doc = source.packument("latest").unwrap();
        assert_eq!(doc["dist-tags"]["latest"], json!(["one", null, 2]));
        assert_eq!(doc["versions"]["one,,2"]["dist"]["tarball"], url);
    }
}

// npm/pacote v22.0.1 test/dir.js "dir with integrity", extended to
// Fetcher's ssri.parse and DirFetcher's String(this.integrity).
#[test]
fn directory_metadata_formats_integrity_without_relaxing_verification() {
    let tmp = package(r#"{"name":"demo","version":"1.0.0"}"#);
    let grouped = "sha512-abc sha512-ghi sha1-def";
    for (input, expected) in [
        (" sha512-abc   sha1-def sha512-ghi ", Some(grouped)),
        ("invalid", None),
        ("", None),
    ] {
        let options = Options {
            integrity: Some(input),
            ..opts()
        };
        let fetcher = DirFetcher::open(tmp.path(), "file:demo", options).unwrap();
        assert_eq!(fetcher.manifest()["_integrity"], json!(expected));
        let doc = fetcher.packument("latest").unwrap();
        let dist = &doc["versions"]["1.0.0"]["dist"];
        assert_eq!(dist["integrity"], json!(expected));
        assert!(fetcher.tarball().is_err());
    }
}

#[test]
fn basic_and_integrity() {
    const RAW: &str = include_str!("fixtures/abbrev-original.json");
    let tmp = package(RAW);
    let root = tmp.path();
    let from = "file:test/fixtures/abbrev";
    let raw: Value = serde_json::from_str(RAW).unwrap();
    for integrity in [
        None,
        Some("sha512-whatever-this-is-only-checked-if-we-extract-it"),
    ] {
        let f = DirFetcher::open(
            root,
            from,
            Options {
                integrity,
                ..opts()
            },
        )
        .unwrap();
        assert_eq!(DirFetcher::TYPES, ["directory"]);
        let mut expected = raw.clone();
        expected["_from"] = from.into();
        expected["_id"] = "abbrev@1.1.1".into();
        expected["_integrity"] = integrity.into();
        expected["_resolved"] = json!(root);
        assert_eq!(f.manifest(), &expected);
        let mut version = expected.clone();
        version["dist"] =
            json!({"integrity":integrity,"tarball":format!("file:{}",root.display())});
        assert_eq!(
            f.packument("latest").unwrap(),
            json!({"name":"abbrev","dist-tags":{"latest":"1.1.1"},"versions":{"1.1.1":version}})
        );
        let out = tempfile::tempdir().unwrap();
        if integrity.is_some() {
            assert!(
                f.extract(out.path())
                    .unwrap_err()
                    .to_string()
                    .starts_with("EINTEGRITY")
            );
            assert_eq!(out.path().read_dir().unwrap().count(), 0);
        } else {
            let digest = modpkg_ssri::from_data(&f.tarball().unwrap(), "sha512")
                .unwrap()
                .to_string();
            let ptr = std::ptr::from_ref(f.manifest());
            let report = f.extract(out.path()).unwrap();
            assert_eq!(
                report,
                json!({"from":from,"resolved":root,"integrity":digest})
            );
            let fields = report.as_object().unwrap();
            let keys = fields.keys().map(String::as_str).collect::<Vec<_>>();
            assert_eq!(keys, ["resolved", "integrity", "from"]);
            assert_eq!(
                fs::read_to_string(out.path().join("package.json")).unwrap(),
                RAW
            );
            assert_eq!(f.manifest(), &expected);
            assert_eq!(ptr, std::ptr::from_ref(f.manifest()));
        }
    }
}

#[test]
fn patched_dependencies() {
    for (name,original,expected) in [
        ("plain","{\n  \"name\": \"plain\",\n  \"version\": \"1.0.0\",\n  \"main\": \"index.js\"\n}\n".to_owned(),None),
        ("patched-pkg",serde_json::to_string_pretty(&json!({"name":"patched-pkg","version":"1.0.0","main":"index.js","patchedDependencies":{"abbrev@2.0.0":"patches/abbrev@2.0.0.patch"},"license":"MIT"})).unwrap()+"\n",Some(serde_json::to_string_pretty(&json!({"name":"patched-pkg","version":"1.0.0","main":"index.js","license":"MIT"})).unwrap()+"\n")),
        ("min",r#"{"name":"min","version":"1.0.0","patchedDependencies":{"abbrev@2.0.0":"patches/a.patch"}}"#.to_owned(),None),
    ]{
        let tmp=package(&original);
        fs::write(tmp.path().join("index.js"),"module.exports = 1\n").unwrap();
        let f=DirFetcher::open(tmp.path(),"file:pkg",opts()).unwrap();
        let out=tempfile::tempdir().unwrap();
        f.extract(out.path()).unwrap();
        let packed=fs::read_to_string(out.path().join("package.json")).unwrap();
        assert!(!packed.contains("patchedDependencies"));
        assert_eq!(serde_json::from_str::<Value>(&packed).unwrap()["name"],name);
        if name=="plain"{assert_eq!(packed,original);}
        if let Some(expected)=expected{assert_eq!(packed,expected);}
        assert_eq!(fs::read_to_string(tmp.path().join("package.json")).unwrap(),original);
    }
}

// npm/pacote v22.0.1 lib/dir.js #tarOptions runs after packlist.
// Extend test/dir-patched-dependencies.js to changes during enumeration.
#[test]
fn strip_uses_the_manifest_present_after_listing() {
    let plain = r#"{"name":"plain"}"#;
    let patched = r#"{"name":"patched","patchedDependencies":{"x":"patches/x.patch"}}"#;
    for (before, after, expected) in [
        (plain, patched, r#"{"name":"patched"}"#),
        (patched, plain, plain),
    ] {
        let tmp = package(before);
        let list = |root: &Path, pkg: &Value, _: Option<&Path>| {
            assert_eq!(pkg.to_string(), before);
            fs::write(root.join("package.json"), after)?;
            Ok(vec![String::from("package.json")])
        };
        let options = Options {
            packlist: Some(&list),
            ..opts()
        };
        let source = DirFetcher::open(tmp.path(), "file:pkg", options).unwrap();
        let out = tempfile::tempdir().unwrap();
        source.extract(out.path()).unwrap();
        let packed = fs::read_to_string(out.path().join("package.json")).unwrap();
        assert_eq!(packed, expected);
        let original = fs::read_to_string(tmp.path().join("package.json")).unwrap();
        assert_eq!(original, after);
    }
}

// npm/pacote v22.0.1 test/dir-patched-dependencies.js
// "strips patchedDependencies from the packed package.json, preserving formatting".
#[test]
fn stripping_patches_uses_the_parsed_newline_and_indent() {
    let crlf = "{\r\n\r\n\t\"name\": \"demo\"\r\n\r\n}\r\n\r\n";
    for (space, expected) in [
        ("\r  ", "{\"name\":\"demo\"}"),
        ("\n  \n  ", "{\n  \n  \"name\": \"demo\"\n}\n"),
        ("\r\n\r\n\t", crlf),
        ("\n            ", "{\n          \"name\": \"demo\"\n}\n"),
    ] {
        let raw = format!(r#"{{{space}"name":"demo","patchedDependencies":null}}"#);
        let tmp = package(&raw);
        let fetcher = DirFetcher::open(tmp.path(), "file:demo", opts()).unwrap();
        let dest = tempfile::tempdir().unwrap();
        fetcher.extract(dest.path()).unwrap();
        let read = |dir: &Path| fs::read_to_string(dir.join("package.json")).unwrap();
        assert_eq!(read(dest.path()), expected);
        assert_eq!(read(tmp.path()), raw);
    }
}

// npm/cli 7acc3775 pacote/lib/dir.js loads the tree after prepare.
// workspaces/arborist/lib/arborist/load-actual.js calls PackageJson.normalize.
#[test]
fn packlist_sees_normalized_hook_edits_without_rewriting_the_tar_manifest() {
    let tmp = package(r#"{"name":"pkg","scripts":{"prepare":"build"}}"#);
    let edited = json!({
        "name": "pkg", "version": "1.0.0",
        "bin": {"a/run": "old.js", "b/run": "new.js"},
        "bundledDependencies": ["dep"]
    });
    let run = |dir: &Path, _: &Value, _: Option<&str>, _: bool| {
        fs::write(dir.join("package.json"), edited.to_string())
    };
    let list = |dir: &Path, pkg: &Value, ignore: Option<&Path>| {
        assert_eq!(pkg["bin"], json!({"run": "new.js"}));
        assert_eq!(pkg["bundleDependencies"], json!(["dep"]));
        assert!(pkg.get("bundledDependencies").is_none());
        files(dir, pkg, ignore)
    };
    let options = Options {
        prepare: Some(&run),
        packlist: Some(&list),
        ..Default::default()
    };
    let source = DirFetcher::open(tmp.path(), "file:pkg", options).unwrap();
    let out = tempfile::tempdir().unwrap();
    source.extract(out.path()).unwrap();
    let packed = fs::read_to_string(out.path().join("package.json")).unwrap();
    assert_eq!(packed, edited.to_string());
    assert!(source.manifest().get("bin").is_none());
}

// npm/pacote v22.0.1 lib/dir.js #tarOptions stringifies the generated
// manifest only when patchedDependencies is present.
#[test]
fn directory_tarball_uses_javascript_numbers_only_when_stripping_patches() {
    let raw = r#"{"name":"demo","n":[9007199254740993,1e-6,1e+21,-0]}"#;
    let patched = concat!(
        r#"{"name":"demo","n":[9007199254740993,1e-6,1e+21,-0],"#,
        r#""patchedDependencies":null}"#,
    );
    let js = r#"{"name":"demo","n":[9007199254740992,0.000001,1e+21,0]}"#;
    for (source, expected) in [(raw, raw), (patched, js)] {
        let tmp = package(source);
        let fetcher = DirFetcher::open(tmp.path(), "file:demo", opts()).unwrap();
        let dest = tempfile::tempdir().unwrap();
        fetcher.extract(dest.path()).unwrap();
        let read = |dir: &Path| fs::read_to_string(dir.join("package.json")).unwrap();
        assert_eq!(read(dest.path()), expected);
        assert_eq!(read(tmp.path()), source);
    }
}

// npm/pacote v22.0.1 lib/dir.js #tarOptions uses JSON.stringify after
// removing patchedDependencies. Array index names end at 2^32 - 2.
#[test]
fn stripping_patches_keeps_javascript_key_order_recursively() {
    let raw = concat!(
        r#"{"name":"demo","custom":[{"z":1,"4294967295":0,"2":2,"01":3,"1":4,"4294967294":5}],"#,
        r#""patchedDependencies":false,"0":"head"}"#,
    );
    let expected = concat!(
        r#"{"0":"head","name":"demo","custom":["#,
        r#"{"1":4,"2":2,"4294967294":5,"z":1,"4294967295":0,"01":3}]}"#,
    );
    let tmp = package(raw);
    let fetcher = DirFetcher::open(tmp.path(), "file:demo", opts()).unwrap();
    let dest = tempfile::tempdir().unwrap();
    fetcher.extract(dest.path()).unwrap();
    let read = |dir: &Path| fs::read_to_string(dir.join("package.json")).unwrap();
    assert_eq!(read(dest.path()), expected);
    assert_eq!(read(tmp.path()), raw);
}

// npm/pacote v22.0.1 test/fetcher.js "extract" and lib/fetcher.js
// allowGitIgnore apply to directory tarballs after packlist selection.
#[test]
fn directory_extraction_can_preserve_a_selected_gitignore() {
    for both in [false, true] {
        let tmp = package(r#"{"name":"demo","files":[".gitignore",".npmignore"]}"#);
        fs::write(tmp.path().join(".gitignore"), "git").unwrap();
        if both {
            fs::write(tmp.path().join(".npmignore"), "npm").unwrap();
        }
        let source = DirFetcher::open(tmp.path(), "file:demo", opts()).unwrap();
        let bytes = source.tarball().unwrap();
        for allow in [false, true] {
            let fetcher = DirFetcher::open(tmp.path(), "file:demo", opts())
                .unwrap()
                .with_git_ignore(allow);
            assert_eq!(fetcher.tarball().unwrap(), bytes);
            let dest = tempfile::tempdir().unwrap();
            fetcher.extract(dest.path()).unwrap();
            let npm = dest.path().join(".npmignore");
            let git = dest.path().join(".gitignore");
            assert_eq!(git.exists(), allow);
            if allow {
                assert_eq!(fs::read(git).unwrap(), b"git");
            }
            if both {
                assert_eq!(fs::read(npm).unwrap(), b"npm");
            } else if allow {
                assert!(!npm.exists());
            } else {
                assert_eq!(fs::read(npm).unwrap(), b"git");
            }
        }
        assert_eq!(fs::read(tmp.path().join(".gitignore")).unwrap(), b"git");
    }
}

#[test]
fn forwards_global_ignore_file() {
    for path in [None, Some(Path::new("/some/path/to/.npmignore"))] {
        let tmp = package(r#"{"name":"pacote-fwd","version":"1.0.0"}"#);
        fs::write(tmp.path().join("index.js"), "").unwrap();
        let received = Cell::new(false);
        let packlist = |root: &Path, pkg: &Value, ignore: Option<&Path>| {
            received.set(true);
            assert_eq!(ignore, path);
            files(root, pkg, ignore)
        };
        let fetcher = DirFetcher::open(
            tmp.path(),
            "file:pkg",
            Options {
                packlist: Some(&packlist),
                global_ignore_file: path,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!fetcher.tarball().unwrap().is_empty());
        assert!(received.get());
    }
}

#[test]
fn requires_tree() {
    let tmp = package(r#"{"name":"pkg","version":"1.0.0"}"#);
    let f = DirFetcher::open(tmp.path(), "file:pkg", Default::default()).unwrap();
    let dest = tempfile::tempdir().unwrap();
    assert_eq!(
        f.extract(dest.path()).unwrap_err().to_string(),
        "DirFetcher requires either a tree or an Arborist constructor to pack"
    );
}

// npm/cli 7acc3775 pacote/lib/dir.js manifest uses the normalizing
// reader from fetcher.js before any packlist or prepare callback.
#[test]
fn directory_manifest_rejects_falsy_json_before_normalization() {
    for raw in ["null", "false", "0", "-0", r#""""#] {
        let tmp = package(raw);
        let err = DirFetcher::open(tmp.path(), "file:demo", opts())
            .err()
            .unwrap();
        assert_eq!(err.to_string(), "Can not normalize without content", "{raw}");
    }
}

// npm/cli 7acc3775 pacote/lib/dir.js delegates to read-package.js.
// The regular-file guard must preserve Node's readFile diagnostic.
#[test]
fn directory_in_place_of_manifest_preserves_the_read_error() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("package.json")).unwrap();
    let err = DirFetcher::open(tmp.path(), "file:demo", opts())
        .err()
        .unwrap();
    assert_eq!(err.kind(), io::ErrorKind::IsADirectory);
    assert_eq!(
        err.to_string(),
        concat!(
            "EISDIR: Could not read package.json: Error: ",
            "EISDIR: illegal operation on a directory, read"
        )
    );
}

#[test]
fn missing_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("missing");
    let err = DirFetcher::open(&root, "file:missing", opts())
        .err()
        .unwrap();
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
    assert!(
        err.to_string()
            .contains(&format!("open '{}'", root.join("package.json").display()))
    );
}

#[test]
fn propagates_archive_read_failure() {
    let tmp = package(r#"{"name":"pkg","version":"1.0.0"}"#);
    let fetcher = DirFetcher::open(
        tmp.path(),
        "file:pkg",
        Options {
            packlist: Some(&|_, _, _| Err(io::Error::other("fixture read failed"))),
            ..Default::default()
        },
    )
    .unwrap();
    let dest = tempfile::tempdir().unwrap();
    assert_eq!(
        fetcher.extract(dest.path()).unwrap_err().to_string(),
        "fixture read failed"
    );
}

#[test]
fn is_package_bin() {
    use modpkg_pacote::dir::is_package_bin as matches_bin;
    let string = json!({"bin":"foo"});
    let object = json!({"bin":{"bar":"foo"}});
    assert!(matches_bin(&string, "package/foo"));
    assert!(matches_bin(&object, "package/foo"));
    assert!(!matches_bin(&Value::Null, "anything"));
    assert!(!matches_bin(&string, "package/bar"));
    assert!(!matches_bin(&object, "package/bar"));
    // npm/pacote v22.0.1 lib/util/is-package-bin.js uses Object.entries
    // for all truthy non-string bins, including legacy bin arrays.
    let array = json!({"bin":[null, 123, "bin/cli.js", "other.js"]});
    assert!(matches_bin(&array, "package/bin/cli.js"));
    assert!(matches_bin(&array, "root/other.js"));
    assert!(!matches_bin(&array, "package/123"));
    assert!(!matches_bin(&array, "package/bin/other.js"));
    assert!(!matches_bin(&json!({"bin":""}), "package/"));
}

#[test]
fn tar_create_options() {
    let tar = DirFetcher::tar_create_options(Path::new("/home/foo"));
    assert_eq!(tar.cwd, Path::new("/home/foo"));
    assert_eq!(tar.prefix, "package/");
    assert!(tar.portable);
    assert_eq!(tar.gzip_level, 9);
    assert_eq!(tar.mtime, 499_162_500);
    let mut mode = 0o644;
    assert!(tar.filter(&json!({"_resolved":"/home/foo"}), "foo", &mut mode));
    assert_eq!(mode, 0o644);
    let with_bins = DirFetcher::tar_create_options(Path::new("/foo"));
    let manifest = json!({"bin":{"a":"index.js"},"_resolved":"/foo"});
    let accepted = with_bins.filter(&manifest, "index.js", &mut mode);
    assert_eq!(mode, 0o755);
    assert!(accepted);
    let nested = json!({"bin":"bin/cli.js"});
    let mut nested_mode = 0o600;
    assert!(tar.filter(&nested, "package/bin/cli.js", &mut nested_mode));
    assert_eq!(nested_mode, 0o711);
    let array = json!({"bin":["bin/cli.js"]});
    let mut array_mode = 0o640;
    assert!(tar.filter(&array, "package/bin/cli.js", &mut array_mode));
    assert_eq!(array_mode, 0o751);
}

// npm/pacote v22.0.1 test/dir.js "exposes tarCreateOptions method"
// and npm/cli 7acc3775 node-tar mode-fix.js portable file permissions.
#[cfg(unix)]
#[test]
fn portable_tar_modes_preserve_private_files_and_mark_bins() {
    use flate2::read::GzDecoder;
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt;

    let tmp = package(r#"{"name":"demo","bin":{"tool":"tool.js"}}"#);
    let cases = [
        ("private", 0o600, 0o600),
        ("group", 0o640, 0o640),
        ("normal", 0o664, 0o644),
        ("executable", 0o750, 0o750),
        ("readonly", 0o444, 0o644),
        ("tool.js", 0o600, 0o711),
    ];
    for (name, mode, _) in cases {
        let path = tmp.path().join(name);
        fs::write(&path, "data").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }
    let source = DirFetcher::open(tmp.path(), "file:demo", opts()).unwrap();
    let bytes = source.tarball().unwrap();
    let mut archive = tar::Archive::new(GzDecoder::new(bytes.as_slice()));
    let mut modes = BTreeMap::new();
    for entry in archive.entries().unwrap() {
        let entry = entry.unwrap();
        let path = entry.path().unwrap().into_owned();
        modes.insert(path, entry.header().mode().unwrap());
    }
    for (name, _, expected) in cases {
        assert_eq!(modes[&Path::new("package").join(name)], expected);
    }
}

#[test]
fn make_bins_executable() {
    let tmp = package(r#"{"name":"bin-object","version":"1.0.0","bin":{"command":"script.js"}}"#);
    fs::write(tmp.path().join("script.js"), "#!/usr/bin/env node\n").unwrap();
    let f = DirFetcher::open(tmp.path(), "file:test/fixtures/bin-object", opts()).unwrap();
    let out = tempfile::tempdir().unwrap();
    let info = f.extract(out.path()).unwrap();
    assert_eq!(info["resolved"], json!(tmp.path()));
    assert_eq!(info["from"], "file:test/fixtures/bin-object");
    let bytes = f.tarball().unwrap();
    modpkg_ssri::Integrity::parse(info["integrity"].as_str().unwrap())
        .unwrap()
        .check_data(&bytes)
        .unwrap();
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(&bytes[..]));
    let entry = archive
        .entries()
        .unwrap()
        .map(Result::unwrap)
        .find(|entry| entry.path().unwrap() == Path::new("package/script.js"))
        .unwrap();
    assert_eq!(entry.header().mode().unwrap(), 0o755);
    assert_eq!(entry.header().mtime().unwrap(), 499_162_500);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            out.path()
                .join("script.js")
                .metadata()
                .unwrap()
                .permissions()
                .mode()
                & 0o111,
            0o111
        );
    }
}

#[test]
fn only_prepare_runs_unless_ignored() {
    let tmp = package(
        r#"{"name":"meow","version":"1.0.0","scripts":{"prepare":"noop","prepack":"noop"}}"#,
    );
    let called = Cell::new(false);
    let prepare = |_: &Path, _: &Value, _: Option<&str>, _: bool| {
        called.set(true);
        Ok(())
    };
    let dest = tempfile::tempdir().unwrap();
    DirFetcher::open(
        tmp.path(),
        "file:meow",
        Options {
            prepare: Some(&prepare),
            ignore_scripts: true,
            ..opts()
        },
    )
    .unwrap()
    .extract(dest.path())
    .unwrap();
    assert!(!called.get());
    let missing = DirFetcher::open(tmp.path(), "file:meow", opts()).unwrap();
    assert_eq!(
        missing.tarball().unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
}

// npm/pacote v22.0.1 test/dir.js "with prepare script with scriptshell
// configuration": scriptShell || undefined preserves nonempty strings.
#[test]
fn prepare_defaults_only_an_empty_shell() {
    let tmp = package(r#"{"name":"demo","scripts":{"prepare":"noop"}}"#);
    for shell in [None, Some(""), Some(" "), Some("sh")] {
        for foreground in [false, true] {
            let calls = Cell::new(0);
            let run = |_: &Path, _: &Value, selected: Option<&str>, inherit: bool| {
                calls.set(calls.get() + 1);
                assert_eq!(selected, if shell == Some("") { None } else { shell });
                assert_eq!(inherit, foreground);
                Ok(())
            };
            let options = Options {
                prepare: Some(&run),
                script_shell: shell,
                foreground_scripts: foreground,
                ..opts()
            };
            let fetcher = DirFetcher::open(tmp.path(), "file:demo", options).unwrap();
            fetcher.tarball().unwrap();
            assert_eq!(calls.get(), 1);
        }
    }
}

#[test]
fn prepares_before_packing() {
    // The runner executes only our own synthetic local script. The fixture
    // checks that a development-only input is available before packing, but
    // absent after extraction. Windows exercises shell forwarding using cmd.
    use std::process::{Command, Stdio};
    let platform_shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
    for (shell, foreground) in [(None, false), (Some(platform_shell), false), (None, true)] {
        let raw = json!({"name":"git-prepare-script","version":"1.0.0","main":"index.js","scripts":{"prepare":"node prepare.js"},"license":"ISC","devDependencies":{"abbrev":"^1.1.1"}});
        let tmp = package(&raw.to_string());
        let root = tmp.path();
        fs::create_dir_all(root.join("node_modules/abbrev")).unwrap();
        fs::write(root.join("prepare.js"),r#"const fs=require('node:fs');
if(!fs.existsSync('node_modules/abbrev')) process.exit(1);
fs.writeFileSync('index.js',"if(require('node:fs').existsSync('node_modules/abbrev')) process.exit(1);");
"#).unwrap();
        let calls = Cell::new(0);
        let run = |dir: &Path, pkg: &Value, script_shell: Option<&str>, inherit: bool| {
            calls.set(calls.get() + 1);
            assert_eq!(pkg["scripts"]["prepare"], "node prepare.js");
            assert_eq!(script_shell, shell);
            assert_eq!(inherit, foreground);
            let mut command = if let Some(name) = script_shell {
                let mut shell = Command::new(name);
                shell.args([if cfg!(windows) { "/C" } else { "-c" }, "node prepare.js"]);
                shell
            } else {
                let mut node = Command::new("node");
                node.arg("prepare.js");
                node
            };
            command.env_remove("NODE_OPTIONS").current_dir(dir);
            if !inherit {
                command.stdout(Stdio::piped());
            }
            assert!(command.status()?.success());
            Ok(())
        };
        let prefix = "file:test/fixtures/prepare-script";
        let list = |dir: &Path, package: &Value, ignore: Option<&Path>| {
            let mut paths = files(dir, package, ignore)?;
            paths.retain(|path| path != "node_modules");
            Ok(paths)
        };
        let f = DirFetcher::open(
            root,
            prefix,
            Options {
                prepare: Some(&run),
                packlist: Some(&list),
                script_shell: shell,
                foreground_scripts: foreground,
                ..Default::default()
            },
        )
        .unwrap();
        let mut expected = raw.clone();
        expected["_from"] = prefix.into();
        expected["_id"] = "git-prepare-script@1.0.0".into();
        expected["_integrity"] = Value::Null;
        expected["_resolved"] = json!(root);
        assert_eq!(f.manifest(), &expected);
        expected["dist"] = json!({"integrity":null,"tarball":format!("file:{}",root.display())});
        assert_eq!(
            f.packument("latest").unwrap(),
            json!({"name":"git-prepare-script","dist-tags":{"latest":"1.0.0"},"versions":{"1.0.0":expected}})
        );
        let out = tempfile::tempdir().unwrap();
        let report = f.extract(out.path()).unwrap();
        assert_eq!(report["from"], prefix);
        assert_eq!(report["resolved"], json!(root));
        assert!(report["integrity"].as_str().unwrap().starts_with("sha512-"));
        assert_eq!(calls.get(), 1);
        assert_eq!(
            files(out.path(), &raw, None).unwrap(),
            ["index.js", "package.json", "prepare.js"]
        );
        assert!(
            Command::new("node")
                .arg("index.js")
                .env_remove("NODE_OPTIONS")
                .current_dir(out.path())
                .status()
                .unwrap()
                .success()
        );
    }
}

// npm/pacote v22.0.1 test/dir.js "basic" and "dir with integrity".
// Directory and file packuments both use lib/file.js packument().
#[test]
fn packument_defaults_the_tag_and_replaces_dist_without_mutating_the_manifest() {
    let tmp = package(r#"{"name":"pkg","version":"1.0.0","dist":{"old":true}}"#);
    let fetcher = DirFetcher::open(tmp.path(), "file:pkg", opts()).unwrap();
    let manifest = fetcher.manifest();
    fn keys(value: &Value) -> Vec<&str> {
        value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect()
    }
    assert!(keys(manifest).ends_with(&["_integrity", "_resolved", "_from"]));
    for (tag, expected) in [("", "latest"), ("beta", "beta")] {
        let pack = fetcher.packument(tag).unwrap();
        assert_eq!(pack["dist-tags"], json!({(expected):"1.0.0"}));
        let dist = &pack["versions"]["1.0.0"]["dist"];
        let path = manifest["_resolved"].as_str().unwrap();
        assert_eq!(dist["tarball"], format!("file:{path}"));
        assert!(dist["integrity"].is_null());
        assert_eq!(keys(dist), ["tarball", "integrity"]);
    }
    assert_eq!(manifest["dist"], json!({"old":true}));
}
