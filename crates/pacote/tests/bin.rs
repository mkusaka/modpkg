//! npm/pacote test/bin.js. Use a command callback in place of the JS
//! module mock, plus the original abbrev archive for end-to-end I/O.
use modpkg_pacote::bin::{Command, USAGE, fetch, parse, parse_arg, run};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs};

fn options(args: &[&str]) -> Value {
    parse(
        &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        "/home",
    )
}
#[test]
fn parse_one() {
    for (arg, key, v) in [
        ("--foo-bar=baz=boo", "fooBar", json!("baz=boo")),
        ("--tag=boo", "defaultTag", json!("boo")),
        ("--foo", "foo", json!(true)),
        ("--path=~", "path", json!("/home")),
        ("--no-foo", "foo", json!(false)),
    ] {
        assert_eq!(parse_arg(arg, "/home"), (key.into(), v));
    }
}
#[test]
fn parse_options() {
    for (flag, b) in [("--no-json", false), ("--json", true)] {
        assert_eq!(
            options(&["a", "b", "--foo", flag]),
            json!({"_":["a","b"],"foo":true,"json":b,"cache":"/home/.npm/_cacache"})
        );
    }
    assert_eq!(
        options(&["a", "b", "--", "--json"]),
        json!({"_":["a","b","--json"],"cache":"/home/.npm/_cacache"})
    );
    assert_eq!(options(&["-h"])["help"], true);
}

fn response(info: &Value, cmd: Command<'_>, spec: &str) -> Result<Option<Value>, String> {
    let value = match cmd {
        Command::Resolve if spec == "fail" => return Err("fail".into()),
        Command::Resolve if spec == "string" => json!("just a string"),
        Command::Resolve => json!({"method":"resolve","spec":spec,"conf":info}),
        Command::Manifest => {
            json!({"method":"manifest","spec":spec,"conf":info,"_resolved":"manifest resolved","_integrity":"manifest integrity","_from":"manifest from"})
        }
        Command::Packument => json!({"method":"packument","spec":spec,"conf":info}),
        Command::Tarball(Some(file)) => {
            json!({"method":"tarball","spec":spec,"file":file,"conf":info})
        }
        Command::Tarball(None) => return Ok(None),
        Command::Extract(dest) => {
            json!({"method":"extract","spec":spec,"dest":dest,"conf":info})
        }
    };
    Ok(Some(value))
}

fn mock(args: &[&str]) -> Result<Option<Value>, String> {
    let conf = options(args);
    run(&conf, false, |cmd, spec| {
        let mut info = conf.clone();
        info.as_object_mut().unwrap().shift_remove("_");
        response(&info, cmd, spec)
    })
}

// npm/pacote v22.0.1 test/bin.js:115. The independent TAP snapshots in
// tap-snapshots/test/bin.js.test.cjs are represented as JSON. Errors
// carry their message, and the fixture uses npm's {HOME} substitution.
#[test]
fn main_output_snapshots() {
    let raw =
        include_str!("fixtures/pacote-main.json").replace("{VERSION}", env!("CARGO_PKG_VERSION"));
    let fixtures: Value = serde_json::from_str(&raw).unwrap();
    let cases = fixtures.as_object().unwrap();
    assert_eq!(cases.len(), 12);
    for (name, expected) in cases {
        let args = name
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let result = modpkg_pacote::bin::main(&args, "{HOME}", false, response);
        let log: Vec<_> = result.stdout.into_iter().map(|value| [value]).collect();
        let errors: Vec<_> = result.stderr.into_iter().map(|message| [message]).collect();
        let exit: Vec<_> = result.exit_code.into_iter().collect();
        assert_eq!(
            json!({"loglog":log,"errorlog":errors,"exitlog":exit}),
            *expected,
            "{name}"
        );
    }
}

#[test]
fn help() {
    for flag in ["--help", "-h"] {
        assert_eq!(mock(&[flag]).unwrap(), Some(json!(USAGE)));
        for command in ["resolve", "manifest", "packument", "tarball", "extract"] {
            assert!(USAGE.contains(&format!("pacote {command} ")))
        }
    }
}
#[test]
fn resolved_strings() {
    assert_eq!(
        mock(&["resolve", "string"]).unwrap(),
        Some(json!("just a string"))
    );
    assert_eq!(
        mock(&["resolve", "string", "--json"]).unwrap(),
        Some(json!("\"just a string\""))
    );
}
#[test]
fn main_commands() {
    let conf = json!({"cache":"/home/.npm/_cacache"});
    for (args, expected) in [
        (
            vec!["resolve", "foo@bar"],
            json!({"method":"resolve","spec":"foo@bar","conf":conf}),
        ),
        (
            vec!["resolve", "foo@bar", "--long"],
            json!({"resolved":"manifest resolved","integrity":"manifest integrity","from":"manifest from"}),
        ),
        (
            vec!["manifest", "bar@foo"],
            json!({"method":"manifest","spec":"bar@foo","conf":conf,"_resolved":"manifest resolved","_integrity":"manifest integrity","_from":"manifest from"}),
        ),
        (
            vec!["packument", "paku@mint"],
            json!({"method":"packument","spec":"paku@mint","conf":conf}),
        ),
        (
            vec!["tarball", "tar@ball", "file.tgz"],
            json!({"method":"tarball","spec":"tar@ball","file":"file.tgz","conf":conf}),
        ),
        (
            vec!["extract", "npm@latest-6", "folder", "--json"],
            json!({"method":"extract","spec":"npm@latest-6","dest":"folder","conf":{"cache":"/home/.npm/_cacache","json":true}}),
        ),
    ] {
        assert_eq!(
            mock(&args).unwrap().unwrap(),
            serde_json::to_string_pretty(&expected).unwrap()
        );
    }
    assert_eq!(
        mock(&["extract", "npm@latest-6", "folder", "--no-json"])
            .unwrap()
            .unwrap(),
        json!({"method":"extract","spec":"npm@latest-6","dest":"folder","conf":{"cache":"/home/.npm/_cacache","json":false}})
    );
}
#[test]
fn errors() {
    assert_eq!(
        mock(&["blerg", "glorb", "glork"]).unwrap_err(),
        "bad command: blerg"
    );
    assert_eq!(mock(&["resolve", "fail"]).unwrap_err(), "fail");
}

// npm/pacote v22.0.1 test/fetcher.js "tarballFile" and #tarballFromCache.
// A verified cache hit does not run the source stream's extra hashing.
#[test]
fn file_tarball_report_preserves_the_cached_pin() {
    let data = include_bytes!("fixtures/abbrev-1.1.1.tgz");
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("cache");
    let sri = modpkg_ssri::from_data(data, "sha256").unwrap().to_string();
    let pin = modpkg_ssri::Integrity::parse(&sri).unwrap();
    modpkg_cacache::write(&cache, &pin, data).unwrap();
    fs::write(root.join("pkg.tgz"), b"unused").unwrap();
    let mut conf = options(&["tarball", "pkg.tgz", "copy.tgz"]);
    conf["cache"] = json!(cache);
    conf["integrity"] = json!(sri);
    conf["offline"] = true.into();
    let mut output = Vec::new();
    let result = fetch(
        root,
        &conf,
        &BTreeMap::new(),
        Command::Tarball(Some("copy.tgz")),
        "pkg.tgz",
        &mut output,
    )
    .unwrap()
    .unwrap();
    assert_eq!(result["integrity"], sri);
    assert!(output.is_empty());
    assert_eq!(fs::read(root.join("copy.tgz")).unwrap(), data.as_slice());
}

#[test]
fn file_commands() {
    const ARCHIVE: &[u8] = include_bytes!("fixtures/abbrev-1.1.1.tgz");
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let home = root.display().to_string();
    let env = BTreeMap::from([
        ("HOME".to_owned(), home.clone()),
        ("PREFIX".to_owned(), home.clone()),
    ]);
    let file = root.join("abbrev.tgz");
    fs::write(&file, ARCHIVE).unwrap();
    let call = |args: &[&str]| {
        let mut conf = options(args);
        conf["cache"] = json!(root.join("cache"));
        conf["offline"] = true.into();
        let mut buf = Vec::new();
        let value = run(&conf, true, |cmd, spec| {
            fetch(root, &conf, &env, cmd, spec, &mut buf)
        });
        (value, buf)
    };
    let resolved = json!(file.canonicalize().unwrap());
    assert_eq!(
        call(&["resolve", "abbrev.tgz"]).0.unwrap(),
        Some(resolved.clone())
    );
    let info = call(&["resolve", "abbrev.tgz", "--long"])
        .0
        .unwrap()
        .unwrap();
    assert_eq!(
        info,
        json!({"resolved":resolved,"from":"file:abbrev.tgz","integrity":modpkg_ssri::from_data(ARCHIVE,"sha512").unwrap().to_string()})
    );
    assert_eq!(
        call(&["manifest", "abbrev.tgz"]).0.unwrap().unwrap()["_id"],
        "abbrev@1.1.1"
    );
    assert_eq!(
        call(&["packument", "abbrev.tgz", "--tag=test"])
            .0
            .unwrap()
            .unwrap()["dist-tags"]["test"],
        "1.1.1"
    );
    for args in [
        vec!["tarball", "abbrev.tgz"],
        vec!["tarball", "abbrev.tgz", "-"],
    ] {
        assert_eq!(call(&args), (Ok(None), ARCHIVE.to_vec()));
    }
    let save = ["tarball", "abbrev.tgz", "copy.tgz"];
    // npm/pacote v22.0.1 test/bin.js "tarball tar@ball file.tgz" and
    // test/fetcher.js "tarballFile": named outputs return the source info.
    let (result, stdout) = call(&save);
    assert!(stdout.is_empty());
    let saved = result.unwrap().unwrap();
    assert_eq!(saved, info);
    let fields: Vec<_> = saved
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(fields, ["integrity", "resolved", "from"]);
    assert!(call(&save).0.is_err());
    assert_eq!(fs::read(root.join("copy.tgz")).unwrap(), ARCHIVE);
    #[cfg(unix)]
    {
        // npm/cli 7acc3775 fs-minipass/lib/index.js WriteStream uses
        // the same creation mode as the fs::write fixture above.
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode(&root.join("copy.tgz")), mode(&file));
    }
    let extract = ["extract", "abbrev.tgz", "dir"];
    assert_eq!(call(&extract).0.unwrap().unwrap(), info);
    assert!(call(&extract).0.is_err());
    assert!(root.join("dir/package.json").is_file());
    // npm/pacote v22.0.1 test/fetcher.js "extract" uses separate
    // uncached and cached targets under a new parent directory.
    for dest in ["new/extract/uncached", "new/extract/cached"] {
        let nested = ["extract", "abbrev.tgz", dest];
        assert_eq!(call(&nested).0.unwrap().unwrap(), info);
        let manifest = root.join(dest).join("package.json");
        assert!(manifest.is_file());
        fs::write(&manifest, "keep").unwrap();
        assert!(call(&nested).0.is_err());
        assert_eq!(fs::read_to_string(manifest).unwrap(), "keep");
    }
    let (bad, buf) = call(&["tarball", "abbrev.tgz", "--integrity=bad"]);
    assert!(bad.is_err());
    assert!(buf.is_empty());
}

// npm/pacote test/fetcher.js:217,250,349,375, partial. Verification
// precedes extraction, so a corrupt hit cannot emit tar or zlib events.
#[test]
fn verbose_file_events_follow_verified_cache_reads() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let bytes = include_bytes!("fixtures/abbrev-1.1.1.tgz");
    let name = "fixtures/abbrev-1.1.1.tgz";
    let spec = format!("file:{name}");
    let label = spec.replace('/', std::path::MAIN_SEPARATOR_STR);
    fs::create_dir(root.join("fixtures")).unwrap();
    fs::write(root.join(name), bytes).unwrap();
    let digest = modpkg_ssri::from_data(bytes, "sha512").unwrap();
    let sri = digest.to_string();
    let invoke = |verbose: bool, integrity: &str, dest: &str| {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_modpkg-pacote"));
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("PREFIX", root)
            .args(["extract", &spec, dest, "--cache=cache", "--offline"])
            .arg(format!("--integrity={integrity}"));
        if verbose {
            cmd.arg("--loglevel=verbose");
        }
        cmd.output().unwrap()
    };
    let first = invoke(false, &sri, "first");
    assert!(first.status.success(), "{first:?}");
    assert!(first.stderr.is_empty());
    let hit = invoke(true, &sri, "hit");
    assert!(hit.status.success(), "{hit:?}");
    assert_eq!(first.stdout, hit.stdout);
    assert_eq!(
        String::from_utf8(hit.stderr).unwrap().trim(),
        format!("http cache {label} (cache hit)")
    );

    let hex = digest.hex_digest();
    let entry = root
        .join("cache/content-v2/sha512")
        .join(&hex[..2])
        .join(&hex[2..4])
        .join(&hex[4..]);
    let mut bad = bytes.to_vec();
    bad.extend_from_slice(b"wrong content");
    fs::write(&entry, bad).unwrap();
    let refresh = invoke(true, &sri, "refresh");
    assert!(refresh.status.success(), "{refresh:?}");
    assert_eq!(refresh.stdout, first.stdout);
    let logs = String::from_utf8(refresh.stderr).unwrap();
    assert_eq!(
        logs.lines().collect::<Vec<_>>(),
        [
            format!("warn tarball cached data for {label} failed verification. Refreshing cache."),
            format!("verbose tarball reading {label}"),
        ]
    );
    assert_eq!(fs::read(entry).unwrap(), bytes);
    assert!(root.join("refresh/package.json").is_file());

    let wrong = modpkg_ssri::from_data(b"wrong", "sha512")
        .unwrap()
        .to_string();
    for (pin, expected) in [
        (
            "sha512-0",
            vec![format!("warn tarball invalid integrity for {label}")],
        ),
        (
            wrong.as_str(),
            vec![
                format!("verbose tarball reading {label}"),
                format!("warn tarball checksum failed for {label}"),
            ],
        ),
    ] {
        let failure = invoke(true, pin, "rejected");
        assert!(!failure.status.success());
        assert!(failure.stdout.is_empty());
        assert!(!root.join("rejected").exists());
        let logs = String::from_utf8(failure.stderr).unwrap();
        let mut lines = logs.lines().collect::<Vec<_>>();
        assert!(lines.pop().unwrap().starts_with("EINTEGRITY"));
        assert_eq!(lines, expected);
    }
}

// npm/pacote v22.0.1 test/bin.js "parseArg", "run" and "main".
// Values after '=' are strings, including "false" and "0".
#[test]
fn valued_options_follow_pacote_truthiness() {
    // npm/pacote v22.0.1 bin/index.js parseArg + lib/fetcher.js:
    // nonempty string values enable offline mode, even "false".
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().display().to_string();
    let env = BTreeMap::from([
        ("HOME".to_owned(), home.clone()),
        ("PREFIX".to_owned(), home),
    ]);
    for flag in ["--offline=false", "--offline=0", "--offline"] {
        let mut conf = options(&["manifest", "uncached", flag]);
        conf["cache"] = json!(temp.path().join("cache"));
        conf["registry"] = "http://127.0.0.1:1/".into();
        let error = fetch(
            temp.path(),
            &conf,
            &env,
            Command::Manifest,
            "uncached",
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(error.starts_with("ENOTCACHED"), "{flag}: {error}");
    }
    for flag in ["--help=false", "--h=0"] {
        let result = modpkg_pacote::bin::main(&[flag.into()], "/home", true, response);
        assert_eq!(result.stdout, Some(json!(USAGE)));
        assert!(result.stderr.is_empty());
    }
    assert_eq!(
        mock(&["resolve", "foo", "--long=false", "--no-json"]).unwrap(),
        Some(json!({
            "resolved": "manifest resolved",
            "integrity": "manifest integrity",
            "from": "manifest from",
        }))
    );
    let conf = options(&["resolve", "string", "--json=0"]);
    let output = run(&conf, true, |cmd, spec| response(&conf, cmd, spec)).unwrap();
    assert_eq!(output, Some(json!("\"just a string\"")));
}

// npm/pacote v22.0.1 test/bin.js "resolve foo@bar --long" and
// bin/index.js run project manifest properties before rendering.
#[test]
fn long_resolution_omits_missing_fields_but_keeps_explicit_nulls() {
    let args = options(&["resolve", "foo@bar", "--long"]);
    let output = run(&args, false, |cmd, spec| {
        assert_eq!(cmd, Command::Manifest);
        assert_eq!(spec, "foo@bar");
        let manifest = json!({"_from":"foo@bar", "extra":1, "_resolved":null});
        Ok(Some(manifest))
    })
    .unwrap();
    let expected = "{\n  \"resolved\": null,\n  \"from\": \"foo@bar\"\n}";
    assert_eq!(output.as_ref().and_then(Value::as_str), Some(expected));
}

// npm/pacote v22.0.1 test/bin.js "main" and bin/index.js pretty():
// a piped object and an explicit --json both use JSON.stringify(..., 0, 2).
#[test]
fn generated_json_preserves_number_spelling_and_index_order() {
    let source = json!({
        "z":1.0, "10":1e21, "2":-0.0, "items":[{"x":1e-7, "1":9007199254740993_u64}]
    });
    let expected = r#"{
  "2": 0,
  "10": 1e+21,
  "z": 1,
  "items": [
    {
      "1": 9007199254740992,
      "x": 1e-7
    }
  ]
}"#;
    for (args, tty) in [
        (options(&["manifest", "foo"]), false),
        (options(&["manifest", "foo", "--json"]), true),
    ] {
        let output = run(&args, tty, |_, _| Ok(Some(source.clone()))).unwrap();
        assert_eq!(output.as_ref().and_then(Value::as_str), Some(expected));
    }
    let args = options(&["manifest", "foo", "--no-json"]);
    let raw = run(&args, false, |_, _| Ok(Some(source.clone()))).unwrap();
    assert_eq!(raw, Some(source));
}

#[test]
fn falsy_fetch_results_do_not_decorate_stdout() {
    let args = ["tarball".into(), "foo".into(), "--json".into()];
    for value in [Value::Null, json!(false), json!(0), json!("")] {
        let result = modpkg_pacote::bin::main(&args, "/home", false, |_, _, _| Ok(Some(value)));
        assert_eq!(result.stdout, None);
        assert!(result.stderr.is_empty());
        assert_eq!(result.exit_code, None);
    }
}
