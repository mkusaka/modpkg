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

fn mock(args: &[&str]) -> Result<Option<Value>, String> {
    let conf = options(args);
    run(&conf, false, |cmd, spec| {
        let mut info = conf.clone();
        info.as_object_mut().unwrap().shift_remove("_");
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
    })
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
    assert_eq!(call(&save), (Ok(None), vec![]));
    assert!(call(&save).0.is_err());
    assert_eq!(fs::read(root.join("copy.tgz")).unwrap(), ARCHIVE);
    let extract = ["extract", "abbrev.tgz", "dir"];
    assert_eq!(call(&extract).0.unwrap().unwrap(), info);
    assert!(call(&extract).0.is_err());
    assert!(root.join("dir/package.json").is_file());
    let (bad, buf) = call(&["tarball", "abbrev.tgz", "--integrity=bad"]);
    assert!(bad.is_err());
    assert!(buf.is_empty());
}
