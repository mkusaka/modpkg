//! Ported from pacote/test/registry.js. Generate scoped and underscore
//! archives locally, and use the original abbrev fixture for rewrite tests.
use modpkg_config::Config;
use modpkg_pacote::registry::RegistryFetcher;
use modpkg_ssri::from_data;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::TcpListener,
    thread::JoinHandle,
};

const ZERO: &str = "sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==";
const SCOPED: &str = "@isaacs/namespace-test";
const ABBREV: &[u8] = include_bytes!("fixtures/abbrev-1.1.1.tgz");

fn archive(name: &str, version: &str) -> Vec<u8> {
    archive_with_files(name, version, &[])
}

fn archive_with_files(name: &str, version: &str, files: &[(&str, &str)]) -> Vec<u8> {
    use flate2::{Compression, write::GzEncoder};
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    let manifest = json!({"name":name,"version":version}).to_string();
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o644);
    header.set_size(manifest.len() as u64);
    tar.append_data(&mut header, "package/package.json", manifest.as_bytes())
        .unwrap();
    for &(path, text) in files {
        header.set_size(text.len() as u64);
        tar.append_data(&mut header, path, text.as_bytes()).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

struct Fixture {
    _temp: tempfile::TempDir,
    config: Config,
    server: JoinHandle<()>,
    resolved: String,
    sri: String,
}
fn fixture(
    name: &str,
    version: &str,
    data: &[u8],
    fetch_tar: bool,
    options: &[(&str, &str)],
    modify: impl FnOnce(&mut Value),
) -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    let mut opts = BTreeMap::from([
        (
            "cache".into(),
            temp.path().join("cache").display().to_string(),
        ),
        ("registry".into(), base.clone()),
        ("fetch-retries".into(), "0".into()),
        ("fetch-timeout".into(), "3000".into()),
    ]);
    for &(key, val) in options {
        opts.insert(key.into(), val.into());
    }
    let config = Config::load_from(temp.path(), &BTreeMap::new(), &opts, None).unwrap();
    let path = format!(
        "{name}/-/{}-{version}.tgz",
        name.rsplit('/').next().unwrap()
    );
    let resolved = format!("{base}{path}");
    let sri = from_data(data, "sha512").unwrap().to_string();
    let mut pack = json!({"name":name,"dist-tags":{"latest":version},"versions":{(version):{
        "name":name,"version":version,"_test":true,
        "dist":{"tarball":resolved,"integrity":sri,"signatures":[{"keyid":"fixture","sig":"opaque"}]}
    }}});
    modify(&mut pack);
    let mut requests = vec![(name.replace('/', "%2f"), pack.to_string().into_bytes())];
    if fetch_tar {
        requests.push((path, data.to_vec()));
    }
    let server = std::thread::spawn(move || {
        for (path, data) in requests {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0; 4096];
            let mut n = 0;
            while !buf[..n].ends_with(b"\r\n\r\n") {
                let count = sock.read(&mut buf[n..]).unwrap();
                assert_ne!(count, 0);
                n += count;
            }
            assert!(buf[..n].starts_with(format!("GET /{path} ").as_bytes()));
            write!(
                sock,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                data.len()
            )
            .unwrap();
            sock.write_all(&data).unwrap();
        }
    });
    Fixture {
        _temp: temp,
        config,
        server,
        resolved,
        sri,
    }
}

#[test]
fn unqualified_registry_package() {
    for (name, version) in [("underscore", "1.5.1"), (SCOPED, "1.0.0")] {
        let bytes = archive(name, version);
        let weak = from_data(&bytes, "sha1").unwrap();
        let f = fixture(name, version, &bytes, true, &[], |pack| {
            if name == "underscore" {
                let dist = &mut pack["versions"][version]["dist"];
                dist.as_object_mut().unwrap().remove("integrity");
                dist["shasum"] = weak.hex_digest().into();
            }
        });
        let mut fetcher = RegistryFetcher::new(&f.config, name, "", None).unwrap();
        assert_eq!(fetcher.resolve().unwrap(), f.resolved);
        let pkg = fetcher.manifest().unwrap();
        assert_eq!(pkg["version"], version);
        assert_eq!(pkg["_id"], format!("{name}@{version}"));
        assert_eq!(pkg["_from"], format!("{name}@*"));
        let keys: Vec<_> = pkg
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .filter(|key| matches!(*key, "_resolved" | "_from" | "_integrity"))
            .collect();
        assert_eq!(keys, ["_resolved", "_from", "_integrity"]);
        assert!(pkg.get("_time").is_none());
        let ptr = std::ptr::from_ref(pkg);
        assert_eq!(ptr, std::ptr::from_ref(fetcher.manifest().unwrap()));
        let dest = tempfile::tempdir().unwrap();
        let result = fetcher.extract(dest.path()).unwrap();
        let sri = if name == "underscore" {
            format!("{weak} {}", f.sri)
        } else {
            f.sri
        };
        assert_eq!(
            result,
            json!({"resolved":f.resolved,"integrity":sri,"from":format!("{name}@*")})
        );
        assert!(dest.path().join("package.json").is_file());
        f.server.join().unwrap();
    }
}

// npm/pacote v22.0.1 lib/registry.js manifest() normalizes the picked bin
// before trying to resolve dist.tarball. Reject the whole array on failure.
#[test]
fn invalid_registry_bin_is_reported_before_missing_tarball() {
    use modpkg_pacote::registry::from_packument;

    let record = json!({"name":SCOPED,"version":"1.2.3","bin":["cli.js",false],"dist":{}});
    let pack = json!({"name":SCOPED,"versions":{"1.2.3":record}});
    let err = from_packument(&pack, SCOPED, "^1", &Default::default()).unwrap_err();
    assert_eq!(
        err,
        concat!(
            r#"ERR_INVALID_ARG_TYPE: The "path" argument must be of type string. "#,
            "Received type boolean (false)"
        )
    );
    assert_eq!(pack["versions"]["1.2.3"], record);
}

// npm/pacote v22.0.1 test/registry.js "scoped, no tag or version"
// and lib/registry.js manifest() with @npmcli/package-json normalization.
#[test]
fn registry_manifest_normalizes_a_copy_after_identity_checks() {
    let f = fixture(SCOPED, "1.2.3", ABBREV, false, &[], |pack| {
        let record = &mut pack["versions"]["1.2.3"];
        record["dependencies"] = json!({"bar":"1","opt":"2"});
        record["optionalDependencies"] = json!({"opt":"3"});
        record["bundledDependencies"] = true.into();
        record["funding"] = "https://example.test".into();
        record["scripts"] = json!({"test":"ok","bad":123});
        record["bin"] = "./cli.js".into();
    });
    let mut source = RegistryFetcher::new(&f.config, SCOPED, "", None).unwrap();
    let pkg = source.manifest().unwrap();
    assert_eq!(pkg["_id"], format!("{SCOPED}@1.2.3"));
    assert_eq!(pkg["_test"], true);
    assert_eq!(pkg["bundleDependencies"], json!(["bar", "opt"]));
    assert!(pkg.get("bundledDependencies").is_none());
    assert_eq!(pkg["dependencies"], json!({"bar":"1"}));
    assert_eq!(pkg["optionalDependencies"], json!({"opt":"3"}));
    assert_eq!(pkg["funding"], json!({"url":"https://example.test"}));
    assert_eq!(pkg["scripts"], json!({"test":"ok"}));
    assert_eq!(pkg["bin"], json!({"namespace-test":"cli.js"}));
    let raw = &source.packument().unwrap()["versions"]["1.2.3"];
    assert_eq!(raw["dependencies"]["opt"], "2");
    assert_eq!(raw["funding"], "https://example.test");
    assert_eq!(raw["scripts"]["bad"], 123);
    f.server.join().unwrap();
}

// npm/cli 7acc3775 pacote/lib/registry.js manifest() applies
// @npmcli/package-json/lib/normalize.js bin cleanup after pickManifest.
#[test]
fn registry_manifest_cleans_bin_targets_without_mutating_the_packument() {
    let bins = json!({"cli":"./bin:cli.js","ignore":"::","regular":"./bin/main.js"});
    let f = fixture(SCOPED, "1.2.3", ABBREV, false, &[], |pack| {
        pack["versions"]["1.2.3"]["bin"] = bins.clone();
    });
    let mut source = RegistryFetcher::new(&f.config, SCOPED, "", None).unwrap();
    let pkg = source.manifest().unwrap();
    let expected = json!({"cli":"bin/cli.js","regular":"bin/main.js"});
    assert_eq!(pkg["bin"], expected);
    let pack = source.packument().unwrap();
    assert_eq!(pack["versions"]["1.2.3"]["bin"], bins);
    f.server.join().unwrap();
}

// npm/pacote v22.0.1 lib/registry.js manifest() checks the original
// value's truthiness even when Date.parse coerced it during selection.
#[test]
fn publication_time_keeps_the_selected_json_value() {
    for (time, present) in [
        (json!(2021), true),
        (json!(["2021-01-01"]), true),
        (json!(0), false),
        (json!(""), false),
    ] {
        let f = fixture("demo", "1.2.3", ABBREV, false, &[], |pack| {
            pack["time"] = json!({"1.2.3":time});
        });
        let mut fetcher = RegistryFetcher::new(&f.config, "demo", "1.2.3", None)
            .unwrap()
            .with_full_metadata();
        let record = fetcher.manifest().unwrap();
        assert_eq!(record.get("_time"), present.then_some(&time));
        f.server.join().unwrap();
    }
}

// npm/pacote v22.0.1 test/registry.js "underscore, no tag or version"
// and lib/registry.js manifest() with the full packument's time map.
#[test]
fn publication_time_uses_selected_version_and_from_uses_requested_range() {
    let published = "2022-03-01T00:00:00.000Z";
    let f = fixture("foo", "1.2.3", ABBREV, false, &[], |pack| {
        pack["time"] = json!({"1.2.3":published,"1.0.0":"2020-01-01T00:00:00.000Z"});
        pack["versions"]["1.2.3"]["_from"] = "old".into();
        pack["versions"]["1.2.3"]["_time"] = "old".into();
    });
    let mut fetcher = RegistryFetcher::new(&f.config, "foo", "^1", None)
        .unwrap()
        .with_full_metadata();
    let manifest = fetcher.manifest().unwrap();
    assert_eq!(manifest["_time"], published);
    assert_eq!(manifest["_from"], "foo@^1");
    let source = &fetcher.packument().unwrap()["versions"]["1.2.3"];
    assert_eq!(source["_time"], "old");
    assert_eq!(source["_from"], "old");
    f.server.join().unwrap();
}

// npm/pacote v22.0.1 bin/index.js parseArg and lib/fetcher.js allowGitIgnore.
#[test]
fn registry_extract_respects_the_pacote_ignore_option() {
    use modpkg_pacote::bin::{Command, fetch, parse};

    let data = archive_with_files("sample", "1.2.3", &[("package/.gitignore", "git")]);
    for (option, expected, absent) in [
        ("--allow-git-ignore", ".gitignore", ".npmignore"),
        ("--no-allow-git-ignore", ".npmignore", ".gitignore"),
    ] {
        let f = fixture("sample", "1.2.3", &data, true, &[], |_| {});
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut conf = parse(&[option.into()], root.to_str().unwrap());
        conf["cache"] = json!(root.join("cache"));
        conf["registry"] = f.config.registry_for("sample").into();
        let mut stdout = Vec::new();
        let info = fetch(
            root,
            &conf,
            &BTreeMap::new(),
            Command::Extract("dest"),
            "sample@1.2.3",
            &mut stdout,
        )
        .unwrap()
        .unwrap();
        assert_eq!(info["integrity"], f.sri);
        assert!(stdout.is_empty());
        let dest = root.join("dest");
        assert_eq!(std::fs::read(dest.join(expected)).unwrap(), b"git");
        assert!(!dest.join(absent).exists());
        f.server.join().unwrap();
    }
}

// npm/pacote v22.0.1 test/fetcher.js "make bins executable": the
// preloaded manifest supplies the bin list before tar extraction starts.
#[cfg(unix)]
#[test]
fn preloaded_registry_bins_apply_to_exact_archive_paths() {
    use std::os::unix::fs::PermissionsExt;

    let files = [
        ("package/bin/tool.js", "command"),
        ("package/tool.js", "ordinary"),
        ("package/.gitignore", "git"),
    ];
    let data = archive_with_files("sample", "1.2.3", &files);
    let f = fixture("sample", "1.2.3", &data, true, &[], |pack| {
        pack["versions"]["1.2.3"]["bin"] = json!({"command":"./bin/tool.js"});
    });
    let dest = tempfile::tempdir().unwrap();
    let mut fetcher = RegistryFetcher::new(&f.config, "sample", "1.2.3", None)
        .unwrap()
        .with_git_ignore(true);
    fetcher.manifest().unwrap();
    fetcher.extract(dest.path()).unwrap();
    let mode = |file: &str| {
        dest.path()
            .join(file)
            .metadata()
            .unwrap()
            .permissions()
            .mode()
    };
    assert_ne!(mode("bin/tool.js") & 0o100, 0);
    assert_eq!(mode("tool.js") & 0o111, 0);
    assert_eq!(mode(".gitignore") & 0o111, 0);
    f.server.join().unwrap();
}

// npm/pacote v22.0.1 lib/fetcher.js #extract forwards node-tar's
// decoder failure even when dist.integrity verifies the downloaded bytes.
#[test]
fn verified_registry_bytes_can_still_fail_gzip_validation() {
    let mut data = archive("sample", "1.2.3");
    let size = data.len();
    data[size - 8] ^= 1;
    for (bytes, expected) in [
        (data.as_slice(), "Z_DATA_ERROR: incorrect data check"),
        (&data[..size - 7], "Z_BUF_ERROR:"),
    ] {
        let f = fixture("sample", "1.2.3", bytes, true, &[], |_| {});
        let mut fetcher = RegistryFetcher::new(&f.config, "sample", "*", None).unwrap();
        let dest = tempfile::tempdir().unwrap();
        let err = fetcher.extract(dest.path()).unwrap_err();
        assert!(err.starts_with(expected), "{err}");
        f.server.join().unwrap();
    }
}

#[test]
fn invalid_integrity_before_unpack() {
    for extract in [false, true] {
        let f = fixture(SCOPED, "1.0.0", ABBREV, false, &[], |_| {});
        let mut fetcher = RegistryFetcher::new(&f.config, SCOPED, "*", Some(ZERO)).unwrap();
        let dest = tempfile::tempdir().unwrap();
        let err = if extract {
            fetcher.extract(dest.path()).unwrap_err()
        } else {
            fetcher.manifest().unwrap_err()
        };
        assert!(err.starts_with("EINTEGRITY"));
        assert_eq!(dest.path().read_dir().unwrap().count(), 0);
        f.server.join().unwrap();
    }
}

#[test]
fn additional_integrity_algorithm() {
    // Use a valid, wrong SHA-1 pin. The original JS fixture's SHA-1 has
    // an invalid digest length that strict SSRI parsing rejects up front.
    let f = fixture(SCOPED, "1.0.0", ABBREV, true, &[], |_| {});
    let weak = from_data(b"incorrect", "sha1").unwrap().to_string();
    let mut fetcher = RegistryFetcher::new(&f.config, SCOPED, "*", Some(&weak)).unwrap();
    assert_eq!(
        fetcher.manifest().unwrap()["_integrity"],
        format!("{weak} {}", f.sri)
    );
    assert!(fetcher.tarball().unwrap_err().starts_with("EINTEGRITY"));
    f.server.join().unwrap();
}

#[test]
fn matching_integrity_includes_signatures() {
    let f = fixture(SCOPED, "1.0.0", ABBREV, false, &[], |_| {});
    let mut fetcher = RegistryFetcher::new(&f.config, SCOPED, "*", Some(&f.sri)).unwrap();
    let manifest = fetcher.manifest().unwrap();
    assert_eq!(manifest["_integrity"], f.sri);
    assert_eq!(
        manifest["_signatures"],
        json!([{"keyid":"fixture","sig":"opaque"}])
    );
    f.server.join().unwrap();
}

#[test]
fn default_tag() {
    let f = fixture(
        "abbrev",
        "1.1.1",
        ABBREV,
        false,
        &[("tag", "stable")],
        |pack| {
            pack["dist-tags"]["stable"] = "1.1.0".into();
            pack["versions"]["1.1.0"] = json!({"name":"abbrev","version":"1.1.0","dist":{"tarball":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.0.tgz","integrity":ZERO}});
        },
    );
    let mut fetcher = RegistryFetcher::new(&f.config, "abbrev", "", None).unwrap();
    assert_eq!(
        fetcher.resolve().unwrap(),
        "https://registry.npmjs.org/abbrev/-/abbrev-1.1.0.tgz"
    );
    f.server.join().unwrap();
}

#[test]
fn missing_dist_tarball() {
    let f = fixture("no-tarball", "1.2.3", ABBREV, false, &[], |p| {
        p["versions"]["1.2.3"]["dist"] = Value::Null
    });
    let mut fetcher = RegistryFetcher::new(&f.config, "no-tarball", "", None).unwrap();
    assert_eq!(
        fetcher.resolve().unwrap_err(),
        "Invalid package manifest: no `dist.tarball` field (no-tarball)"
    );
    f.server.join().unwrap();
}

// npm/pacote v22.0.1 test/registry.js "packument contentLength from registry".
// Preserve the distinction between a missing header and a measured response.
#[test]
fn registry_metadata_content_length() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let config = Config::load_from(
        dir.path(),
        &BTreeMap::new(),
        &BTreeMap::from([
            ("registry".into(), base),
            ("cache".into(), dir.path().display().to_string()),
            ("fetch-retries".into(), "0".into()),
        ]),
        None,
    )
    .unwrap();
    let body = r#"{ "name": "underscore" }"#;
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0; 4096];
            let mut n = 0;
            while !buf[..n].ends_with(b"\r\n\r\n") {
                let count = sock.read(&mut buf[n..]).unwrap();
                assert_ne!(count, 0);
                n += count;
            }
            write!(sock, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}").unwrap();
        }
    });
    for full in [false, true] {
        let mut source = RegistryFetcher::new(&config, "underscore", "", None).unwrap();
        if full {
            source = source.with_full_metadata();
        }
        let pack = source.packument().unwrap();
        assert_eq!(pack["name"], "underscore");
        assert!(pack.get("_contentLength").is_none());

        let mut expected = 0;
        let f = fixture("underscore", "1.5.1", ABBREV, false, &[], |pack| {
            pack["_contentLength"] = 1.into();
            expected = pack.to_string().len();
        });
        let mut source = RegistryFetcher::new(&f.config, "underscore", "", None).unwrap();
        if full {
            source = source.with_full_metadata();
        }
        assert_eq!(source.packument().unwrap()["_contentLength"], expected);
        f.server.join().unwrap();
    }
    server.join().unwrap();
}

#[test]
fn replace_registry_host() {
    let original = "https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz";
    for mode in [None, Some("npmjs")] {
        let opts = mode
            .map(|m| vec![("replace-registry-host", m)])
            .unwrap_or_default();
        let f = fixture("abbrev", "1.1.1", ABBREV, true, &opts, |p| {
            p["versions"]["1.1.1"]["dist"]["tarball"] = original.into()
        });
        let mut fetcher = RegistryFetcher::new(&f.config, "abbrev", "", None).unwrap();
        let manifest = fetcher.manifest().unwrap();
        assert_eq!(manifest["dist"]["tarball"], original);
        assert_eq!(manifest["_test"], true);
        assert_eq!(fetcher.tarball().unwrap(), ABBREV);
        f.server.join().unwrap();
    }
}

#[test]
fn never_replace_registry_host() {
    // Two independent loopback origins stand in for the configured registry
    // and npmjs. An anonymous cross-origin request needs explicit permission.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let original = format!(
        "http://{}/abbrev/-/abbrev-1.1.1.tgz",
        listener.local_addr().unwrap()
    );
    let f = fixture(
        "abbrev",
        "1.1.1",
        ABBREV,
        false,
        &[("replace-registry-host", "never"), ("allow-remote", "all")],
        |p| p["versions"]["1.1.1"]["dist"]["tarball"] = original.clone().into(),
    );
    let tar = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut buf = [0; 4096];
        let mut n = 0;
        while !buf[..n].ends_with(b"\r\n\r\n") {
            let count = sock.read(&mut buf[n..]).unwrap();
            assert_ne!(count, 0);
            n += count;
        }
        let headers = String::from_utf8_lossy(&buf[..n]).to_lowercase();
        assert!(headers.starts_with("get /abbrev/-/abbrev-1.1.1.tgz "));
        assert!(!headers.contains("authorization"));
        write!(
            sock,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            ABBREV.len()
        )
        .unwrap();
        sock.write_all(ABBREV).unwrap();
    });
    let mut fetcher = RegistryFetcher::new(&f.config, "abbrev", "", None).unwrap();
    assert_eq!(f.config.get("replace-registry-host"), Some("never"));
    assert_eq!(fetcher.manifest().unwrap()["dist"]["tarball"], original);
    assert_eq!(fetcher.tarball().unwrap(), ABBREV);
    assert_eq!(fetcher.manifest().unwrap()["_test"], true);
    f.server.join().unwrap();
    tar.join().unwrap();
}

#[test]
fn cached_packument() {
    use std::sync::Arc;
    let d = tempfile::tempdir().unwrap();
    let cfg = Config::load_from(
        d.path(),
        &BTreeMap::new(),
        &BTreeMap::from([("registry".into(), "http://127.0.0.1:1/".into())]),
        None,
    )
    .unwrap();
    let cache = modpkg_pacote::registry::PackumentCache::new(&cfg);
    let pack = Arc::new(
        json!({"cached":"packument","name":"asdf","versions":{"1.2.3":{"name":"asdf","version":"1.2.3","dist":{"tarball":"http://127.0.0.1:1/asdf/-/asdf-1.2.3.tgz","integrity":ZERO}}}}),
    );
    cache.insert("corgi:http://127.0.0.1:1/asdf".into(), pack.clone());
    let mut fetcher = cache.fetcher("asdf", "1.2", None).unwrap();
    assert!(std::ptr::eq(fetcher.packument().unwrap(), &*pack));
    assert_eq!(
        fetcher.resolve().unwrap(),
        "http://127.0.0.1:1/asdf/-/asdf-1.2.3.tgz"
    );
}

#[test]
fn full_metadata_does_not_reuse_corgi() {
    use std::sync::Arc;
    let f = fixture("underscore", "1.5.1", ABBREV, false, &[], |_| {});
    let cache = modpkg_pacote::registry::PackumentCache::new(&f.config);
    let url = format!("{}underscore", f.config.registry_for("underscore"));
    let short = Arc::new(
        json!({"name":"underscore","versions":{"1.5.1":{"cached":true,"name":"underscore","version":"1.5.1"}}}),
    );
    cache.insert(format!("corgi:{url}"), short.clone());
    let mut fetcher = cache
        .fetcher("underscore", "", None)
        .unwrap()
        .with_full_metadata();
    let full = fetcher.packument().unwrap();
    assert_ne!(full, &*short);
    assert_eq!(&*cache.get(&format!("full:{url}")).unwrap(), full);
    assert!(Arc::ptr_eq(
        &cache.get(&format!("corgi:{url}")).unwrap(),
        &short
    ));
    f.server.join().unwrap();
}

// npm/pacote v22.0.1 test/registry.js, "packument that falls back to fullMetadata".
#[test]
fn fallback_to_full_metadata() {
    for found in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        let cfg = Config::load_from(
            d.path(),
            &BTreeMap::new(),
            &BTreeMap::from([
                ("registry".into(), base.clone()),
                ("fetch-retries".into(), "0".into()),
                ("fetch-timeout".into(), "3000".into()),
                ("cache".into(), d.path().display().to_string()),
            ]),
            None,
        )
        .unwrap();
        let mut pack = json!({
            "name":"no-tarball","dist-tags":{"latest":"1.2.3"},
            "versions":{"1.2.3":{"name":"no-tarball","version":"1.2.3"}}
        });
        let payload = pack.to_string();
        pack["_contentLength"] = payload.len().into();
        let server = std::thread::spawn(move || {
            for abbreviated in [true, false] {
                let (mut sock, _) = listener.accept().unwrap();
                let mut buf = [0; 4096];
                let mut n = 0;
                while !buf[..n].ends_with(b"\r\n\r\n") {
                    let count = sock.read(&mut buf[n..]).unwrap();
                    assert_ne!(count, 0);
                    n += count;
                }
                let req = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                assert_eq!(
                    req.contains("accept: application/vnd.npm.install-v1+json"),
                    abbreviated
                );
                let name = if found {
                    "no-tarball"
                } else {
                    "thing-is-not-here"
                };
                assert!(req.contains(&format!("\r\npacote-pkg-id: registry:{name}\r\n")));
                assert!(req.contains("\r\npacote-req-type: packument\r\n"));
                assert!(req.contains("\r\npacote-version: 22.0.1\r\n"));
                if !abbreviated {
                    assert!(req.contains("\r\naccept: application/json\r\n"));
                }
                let (status, body) = if !abbreviated && found {
                    ("200 OK", payload.as_str())
                } else {
                    ("404 Not Found", r#"{"error":"not found"}"#)
                };
                write!(
                    sock,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let cache = modpkg_pacote::registry::PackumentCache::new(&cfg);
        let mut f = cache
            .fetcher(
                if found {
                    "no-tarball"
                } else {
                    "thing-is-not-here"
                },
                "",
                None,
            )
            .unwrap();
        if found {
            assert_eq!(f.packument().unwrap(), &pack);
            assert!(cache.get(&format!("full:{base}no-tarball")).is_none());
            let cached = cache.get(&format!("corgi:{base}no-tarball")).unwrap();
            assert_eq!(&*cached, &pack);
            let mut next = cache.fetcher("no-tarball", "", None).unwrap();
            assert!(std::ptr::eq(next.packument().unwrap(), &*cached));
        } else {
            assert!(f.resolve().unwrap_err().starts_with("E404"));
        }
        assert!(f.full_metadata());
        server.join().unwrap();
    }
}

// npm/pacote test/registry.js, public key and signed metadata only.
const KEY_ID: &str = "SHA256:jl3bwswu80PjjokCgh0o2w5c2U4LhQAE57gj9cz1kzA";
const PUBLIC_KEY: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE1Olb3zMAFFxXKHiIkQO5cJ3Yhl5i6UPp+IhuteBJbuHcA5UogKo0EWtlWwW6KSaKoTNEYL7JlCQiVnkhBktUgg==";
const SIGNATURE: &str = "MEQCIHXwKYe70+xcDOvFhM1etZQFUKEwz9VarppUbp5/Ie1+AiAM7aZcT1a2JR0oF/XwjNb13YEHwiagnDapLgYbklRvtA==";
const INTEGRITY: &str = "sha512-5ZYe1LgwHIaag0p9loMwsf5N/wJ4XAuHVNhSO+qulQOXWnyJVuco6IZjo+5u4ZLF/GimdHJcX+QK892ONfOCqQ==";
fn public_key() -> Value {
    json!({"keyid":KEY_ID,"expires":null,"key":PUBLIC_KEY,"keytype":"ecdsa-sha2-nistp256","scheme":"ecdsa-sha2-nistp256"})
}
fn signed_manifest() -> Value {
    json!({"name":SCOPED,"version":"1.0.0","dist":{"integrity":INTEGRITY,"tarball":"https://registry.npmjs.org/@isaacs/namespace-test/-/namespace-test-1.0.0.tgz","signatures":[{"keyid":KEY_ID,"sig":SIGNATURE}]}})
}
fn signed() -> Fixture {
    fixture(SCOPED, "1.0.0", ABBREV, false, &[], |p| {
        p["versions"]["1.0.0"] = signed_manifest();
        p["time"] = json!({"1.0.0":"2019-06-28T18:46:27.981Z"});
        p["policyRestrictions"] = json!({"versions":{}});
    })
}

#[test]
fn verifies_signed_manifest() {
    let keys = [public_key()];
    for (name, spec, avoid) in [
        (SCOPED, "*", false),
        (SCOPED, "1.0.0", false),
        ("myalias", "npm:@isaacs/namespace-test@1.0.0", false),
        (SCOPED, "1.0.0", true),
    ] {
        let f = signed();
        let mut fetcher = RegistryFetcher::new(&f.config, name, spec, None)
            .unwrap()
            .with_verification(&keys);
        if avoid {
            fetcher = fetcher.with_avoid("1.0.0");
        }
        let manifest = fetcher.manifest().unwrap();
        assert_eq!(manifest["_id"], "@isaacs/namespace-test@1.0.0");
        assert_eq!(manifest["_integrity"], INTEGRITY);
        assert_eq!(
            manifest["_signatures"],
            signed_manifest()["dist"]["signatures"]
        );
        if avoid {
            assert_eq!(manifest["_shouldAvoid"], true);
        }
        f.server.join().unwrap();
    }
}

#[test]
fn verifies_at_publication_time() {
    for (expiration, valid) in [
        ("2010-01-01T00:00:00.000Z", false),
        ("2020-06-28T18:46:27.981Z", true),
    ] {
        let mut keys = vec![public_key()];
        keys[0]["expires"] = expiration.into();
        if valid {
            keys.push(json!({"keyid":"SHA256:123","expires":null,"key":"123"}));
        }
        let f = signed();
        let mut fetcher = RegistryFetcher::new(&f.config, SCOPED, "", None)
            .unwrap()
            .with_verification(&keys);
        if valid {
            let manifest = fetcher.manifest().unwrap();
            assert_eq!(manifest["_integrity"], INTEGRITY);
            assert_eq!(
                manifest["_signatures"],
                signed_manifest()["dist"]["signatures"]
            );
        } else {
            assert!(
                fetcher
                    .manifest()
                    .unwrap_err()
                    .starts_with("EEXPIREDSIGNATUREKEY")
            );
        }
        f.server.join().unwrap();
    }
}

#[test]
fn requires_matching_public_key() {
    for keys in [vec![], vec![json!({"keyid":"someotherid"})]] {
        let f = signed();
        let mut fetcher = RegistryFetcher::new(&f.config, SCOPED, "", None)
            .unwrap()
            .with_verification(&keys);
        assert!(
            fetcher
                .manifest()
                .unwrap_err()
                .starts_with("EMISSINGSIGNATUREKEY")
        );
        assert!(
            fetcher
                .signature_failure()
                .unwrap()
                .error
                .message
                .contains("@isaacs/namespace-test@1.0.0 has a registry signature")
        );
        f.server.join().unwrap();
    }
}

#[test]
fn invalid_registry_signature() {
    let keys = [public_key()];
    let url = "https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz";
    let f = fixture("abbrev", "1.1.1", ABBREV, false, &[], |p| {
        let dist = &mut p["versions"]["1.1.1"]["dist"];
        dist["tarball"] = url.into();
        dist["signatures"] = json!([{"keyid":KEY_ID,"sig":"nope"}]);
    });
    let mut fetcher = RegistryFetcher::new(&f.config, "abbrev", "", None)
        .unwrap()
        .with_verification(&keys);
    assert!(
        fetcher
            .manifest()
            .unwrap_err()
            .starts_with("EINTEGRITYSIGNATURE")
    );
    let failure = fetcher.signature_failure().unwrap();
    assert_eq!(failure.error.code, "EINTEGRITYSIGNATURE");
    assert!(
        failure
            .error
            .message
            .contains("abbrev@1.1.1 has an invalid registry signature")
    );
    assert_eq!(failure.error.keyid, KEY_ID);
    assert_eq!(failure.error.signature, "nope");
    assert_eq!(failure.resolved, url);
    assert_eq!(failure.integrity, f.sri);
    f.server.join().unwrap();
}

#[test]
fn manifest_identity_must_match_listing() {
    let keys = [public_key()];
    let signed_id = "@isaacs/namespace-test@1.0.0";
    for (name, version, case) in [
        ("victim", "1.0.0", "package"),
        (SCOPED, "1.0.0", "id"),
        (SCOPED, "2.0.0", "version"),
        (SCOPED, "2.0.0", "alongside"),
        (SCOPED, "2.0.0", "staged"),
    ] {
        let f = fixture(name, version, ABBREV, false, &[], |p| {
            p["versions"][version] = signed_manifest();
            match case {
                "id" => p["versions"][version]["_id"] = "another-package@1.0.0".into(),
                "alongside" => p["versions"]["1.0.0"] = signed_manifest(),
                "staged" => {
                    p["versions"] = json!({});
                    p["stagedVersions"] = json!({"versions":{"2.0.0":signed_manifest()}});
                }
                _ => {}
            }
        });
        let mut fetcher = RegistryFetcher::new(&f.config, name, version, None)
            .unwrap()
            .with_verification(&keys);
        if case == "staged" {
            fetcher = fetcher.with_staged();
        }
        assert!(
            fetcher
                .manifest()
                .unwrap_err()
                .starts_with("EMANIFESTMISMATCH")
        );
        let mismatch = fetcher.manifest_mismatch().unwrap();
        let (expected, found, message) = match case {
            "package" => (
                json!("victim"),
                signed_id,
                "victim registry manifest has mismatched package name: expected victim but got @isaacs/namespace-test@1.0.0",
            ),
            "id" => (
                json!(signed_id),
                "another-package@1.0.0",
                "@isaacs/namespace-test@1.0.0 registry manifest has mismatched id: expected @isaacs/namespace-test@1.0.0 but got another-package@1.0.0",
            ),
            _ => (
                json!(["2.0.0"]),
                signed_id,
                "@isaacs/namespace-test@1.0.0 registry manifest has mismatched version: listed in the packument as 2.0.0",
            ),
        };
        assert_eq!(mismatch.expected, expected);
        assert_eq!(mismatch.found, found);
        assert_eq!(mismatch.message, message);
        f.server.join().unwrap();
    }
}

#[test]
fn before_implies_full_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = Config::load_from(
        tmp.path(),
        &BTreeMap::new(),
        &BTreeMap::from([("before".into(), "1979-07-01".into())]),
        None,
    )
    .unwrap();
    let f = RegistryFetcher::new(&cfg, "foo", "", None).unwrap();
    assert!(f.full_metadata());
}

// npm/pacote test/registry.js, "fail resolution if no dist.tarball"
// and "a manifest that lacks integrity" combined for metadata-only dist.
#[test]
fn metadata_only_dist_does_not_authorize_a_download() {
    for dist in [json!({}), json!({"fileCount":3}), json!({"tarball":null})] {
        let f = fixture("a", "1.0.0", ABBREV, false, &[], |pack| {
            pack["versions"]["1.0.0"]["dist"] = dist;
        });
        let mut source = RegistryFetcher::new(&f.config, "a", "", None)
            .unwrap()
            .with_full_metadata();
        let manifest = source.manifest().unwrap();
        assert_eq!(manifest["_from"], "a@*");
        assert_eq!(manifest.get("_resolved"), manifest["dist"].get("tarball"));
        assert!(manifest.get("_integrity").is_none());
        assert!(source.resolve().unwrap_err().contains("no `dist.tarball`"));
        let mut verified = source.with_verification(&[]);
        assert!(verified.manifest().unwrap_err().starts_with("EINTEGRITY"));
        f.server.join().unwrap();
    }
}

#[test]
fn unsigned_metadata_without_a_tarball() {
    let f = fixture("no-tarball", "1.2.3", ABBREV, false, &[], |p| {
        let package = &mut p["versions"]["1.2.3"];
        package.as_object_mut().unwrap().remove("dist");
        for field in [
            "resolved",
            "integrity",
            "_resolved",
            "_integrity",
            "_signatures",
        ] {
            package[field] = "ignored".into();
        }
    });
    let mut fetcher = RegistryFetcher::new(&f.config, "no-tarball", "", None)
        .unwrap()
        .with_verification(&[]);
    let package = fetcher.manifest().unwrap();
    assert_eq!(package["_id"], "no-tarball@1.2.3");
    assert!(package.get("_from").is_none());
    for field in [
        "resolved",
        "integrity",
        "_resolved",
        "_integrity",
        "_signatures",
    ] {
        assert!(package.get(field).is_none());
    }
    assert!(fetcher.tarball().unwrap_err().contains("no `dist.tarball`"));
    assert!(
        modpkg_pacote::registry::from_packument(
            fetcher.packument().unwrap(),
            "no-tarball",
            "*",
            &Default::default()
        )
        .unwrap_err()
        .contains("no `dist.tarball`")
    );
    f.server.join().unwrap();
}

#[test]
fn unverified_attestations_have_no_bundles() {
    let attestations = json!({"url":"https://registry.npmjs.org/-/npm/v1/attestations/sigstore@0.4.0","provenance":{"predicateType":"https://slsa.dev/provenance/v0.2"}});
    let f = fixture("sigstore", "0.4.0", ABBREV, false, &[], |pack| {
        let record = &mut pack["versions"]["0.4.0"];
        let integrity = record["dist"]["integrity"].clone();
        record["dist"] = json!({"integrity":integrity,"attestations":attestations});
        record["_attestationBundles"] = json!(["untrusted"]);
        record["_attestations"] = "untrusted".into();
        record["_resolved"] = "untrusted".into();
    });
    let mut source = RegistryFetcher::new(&f.config, "sigstore", "0.4.0", None).unwrap();
    let package = source.manifest().unwrap();
    assert_eq!(package["_attestations"], attestations);
    assert!(package.get("_attestationBundles").is_none());
    assert!(package.get("_resolved").is_none());
    assert_eq!(package["_integrity"], f.sri);
    assert!(source.resolve().unwrap_err().contains("no `dist.tarball`"));
    f.server.join().unwrap();
}

// npm/pacote v22.0.1 lib/fetcher.js Fetcher.from and bin/index.js
// resolve --long use the target's rawSpec, including implicit wildcards.
#[test]
fn standalone_manifest_reports_the_requested_registry_selector() {
    use modpkg_pacote::bin::{Command, fetch, parse};
    for (spec, expected) in [
        ("abbrev", "abbrev@*"),
        ("abbrev@", "abbrev@*"),
        ("abbrev@ ^1 ", "abbrev@ ^1 "),
        ("alias@npm:abbrev@^1", "abbrev@^1"),
    ] {
        let f = fixture("abbrev", "1.1.1", ABBREV, false, &[], |_| {});
        let root = f._temp.path();
        let home = root.display().to_string();
        let env = BTreeMap::from([
            ("HOME".to_owned(), home.clone()),
            ("PREFIX".to_owned(), home.clone()),
        ]);
        let registry = format!("--registry={}", f.config.registry_for("abbrev"));
        let conf = parse(&[registry], &home);
        let record = fetch(root, &conf, &env, Command::Manifest, spec, &mut Vec::new())
            .unwrap()
            .unwrap();
        assert_eq!(record["_from"], expected);
        assert_eq!(record["_resolved"], f.resolved);
        assert_eq!(record["_integrity"], f.sri);
        assert!(record.get("resolved").is_none());
        assert!(record.get("integrity").is_none());
        f.server.join().unwrap();
    }
}

#[test]
fn standalone_pacote_registry_download_respects_caller_pin() {
    use modpkg_pacote::bin::{fetch, parse, run};
    for pin in [None, Some(ZERO)] {
        let f = fixture("abbrev", "1.1.1", ABBREV, pin.is_none(), &[], |_| {});
        let root = f._temp.path();
        let home = root.display().to_string();
        let env = BTreeMap::from([
            ("HOME".to_owned(), home.clone()),
            ("PREFIX".to_owned(), home.clone()),
        ]);
        let mut conf = parse(
            &[
                "tarball".to_owned(),
                "abbrev@1.1.1".to_owned(),
                format!("--registry={}", f.config.registry_for("abbrev")),
            ],
            &home,
        );
        if let Some(pin) = pin {
            conf["integrity"] = pin.into();
        }
        let mut bytes = Vec::new();
        let result = run(&conf, false, |command, spec| {
            fetch(root, &conf, &env, command, spec, &mut bytes)
        });
        if pin.is_some() {
            assert!(result.unwrap_err().contains("EINTEGRITY"));
            assert!(bytes.is_empty());
        } else {
            assert!(result.unwrap().is_none());
            assert_eq!(bytes, ABBREV);
        }
        f.server.join().unwrap();
    }
}

// Intentional divergence from pacote/test/registry.js:487. Identity is
// mandatory even when no signature verification keys were supplied.
#[test]
fn identity_is_required_without_signature_verification() {
    let f = fixture("victim", "1.0.0", ABBREV, false, &[], |pack| {
        pack["versions"]["1.0.0"] = signed_manifest();
    });
    let cache = modpkg_pacote::registry::PackumentCache::new(&f.config);
    for pin in [None, Some(f.sri.as_str())] {
        let mut source = cache.fetcher("victim", "1.0.0", pin).unwrap();
        assert_eq!(source.manifest().unwrap_err(), "EMANIFESTMISMATCH: victim");
        let mismatch = source.manifest_mismatch().unwrap();
        assert_eq!(mismatch.expected, "victim");
        assert_eq!(mismatch.found, "@isaacs/namespace-test@1.0.0");
    }
    f.server.join().unwrap();
}

// Unlike the mismatched identity in test/registry.js:487, an ordinary
// matching manifest can expose signature metadata without authenticating
// it. Opting into verification must discard the unverified cached result.
#[test]
fn enabling_signature_checks_revalidates_cached_manifest() {
    let keys = [public_key()];
    let f = fixture("abbrev", "1.1.1", ABBREV, false, &[], |pack| {
        let dist = &mut pack["versions"]["1.1.1"]["dist"];
        dist["signatures"] = json!([{"keyid":KEY_ID,"sig":"nope"}]);
    });
    let mut source = RegistryFetcher::new(&f.config, "abbrev", "1.1.1", Some(&f.sri))
        .unwrap()
        .with_full_metadata();
    let pkg = source.manifest().unwrap();
    assert_eq!(pkg["_id"], "abbrev@1.1.1");
    assert_eq!(pkg["_signatures"][0]["sig"], "nope");
    assert!(source.signature_failure().is_none());
    f.server.join().unwrap();
    let mut checked = source.with_verification(&keys);
    let error = checked.manifest().unwrap_err();
    assert!(error.starts_with("EINTEGRITYSIGNATURE"), "{error}");
    assert!(!error.contains("nope"));
    assert_eq!(checked.signature_failure().unwrap().resolved, f.resolved);
    assert_eq!(checked.resolve().unwrap_err(), error);
}

// pacote/test/registry.js:1525. Use the original abbrev archive, whose
// digest is absent from the registry document and computed during extraction.
#[test]
fn compute_missing_archive_digest() {
    let name = "no-integrity";
    let f = fixture(name, "1.2.3", ABBREV, true, &[], |pack| {
        let record = &mut pack["versions"]["1.2.3"];
        let dist = &mut record["dist"];
        dist.as_object_mut().unwrap().shift_remove("integrity");
        dist.as_object_mut().unwrap().shift_remove("signatures");
        record["_integrity"] = ZERO.into();
        record["integrity"] = ZERO.into();
    });
    let cache = modpkg_pacote::registry::PackumentCache::new(&f.config);
    let mut first = cache.fetcher(name, "*", None).unwrap();
    let package = first.manifest().unwrap();
    assert!(package.get("_integrity").is_none());
    assert!(package.get("integrity").is_none());
    let dir = tempfile::tempdir().unwrap();
    let result = first.extract(dir.path()).unwrap();
    assert_eq!(
        result,
        json!({
            "resolved":f.resolved,
            "integrity":"sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pOFkl6xuGrGnXn/VtTNNfNtAfZ9/1RtehkszU9qcTii0Q==",
            "from":"no-integrity@*"
        })
    );
    assert!(dir.path().join("package.json").is_file());
    f.server.join().unwrap();
    let mut second = cache.fetcher(name, "*", None).unwrap();
    assert!(std::ptr::eq(
        first.packument().unwrap(),
        second.packument().unwrap()
    ));
    assert!(second.manifest().unwrap().get("_integrity").is_none());
}

#[test]
fn no_unpinned_archive_from_another_origin() {
    let f = fixture("a", "1.0.0", ABBREV, false, &[], |pack| {
        pack["versions"]["1.0.0"]["dist"] = json!({"tarball":"https://other.invalid/a.tgz"});
    });
    let mut source = RegistryFetcher::new(&f.config, "a", "*", None).unwrap();
    let error = source.tarball().unwrap_err();
    assert!(error.starts_with("EALLOWREMOTE:"), "{error}");
    f.server.join().unwrap();
}

// A document with registry signatures still requires publisher integrity.
#[test]
fn missing_digest_is_rejected_before_unpacking_cached_metadata() {
    let name = "no-integrity";
    let f = fixture(name, "1.2.3", ABBREV, false, &[], |pack| {
        let dist = &mut pack["versions"]["1.2.3"]["dist"];
        dist.as_object_mut().unwrap().shift_remove("integrity");
    });
    let cache = modpkg_pacote::registry::PackumentCache::new(&f.config);
    let mut first = cache.fetcher(name, "*", None).unwrap();
    let mut second = cache.fetcher(name, "*", None).unwrap();
    let expected = "EINTEGRITY: missing package digest";
    assert_eq!(first.manifest().unwrap_err(), expected);
    f.server.join().unwrap();
    let a = first.packument().unwrap();
    let b = second.packument().unwrap();
    assert!(std::ptr::eq(a, b));
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(second.extract(dir.path()).unwrap_err(), expected);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

// A caller-supplied lock pin must be checked even without a registry digest.
#[test]
fn missing_registry_digest_uses_an_independent_lock_pin() {
    let name = "no-integrity";
    let data = archive(name, "1.2.3");
    for valid in [true, false] {
        let f = fixture(name, "1.2.3", &data, true, &[], |pack| {
            let dist = &mut pack["versions"]["1.2.3"]["dist"];
            dist.as_object_mut().unwrap().shift_remove("integrity");
            dist.as_object_mut().unwrap().shift_remove("signatures");
        });
        let cache = modpkg_pacote::registry::PackumentCache::new(&f.config);
        let pin = if valid { f.sri.as_str() } else { ZERO };
        let mut pinned = cache.fetcher(name, "*", Some(pin)).unwrap();
        let mut unpinned = cache.fetcher(name, "*", None).unwrap();
        let manifest = pinned.manifest().unwrap();
        assert_eq!(manifest["_integrity"], pin);
        assert!(manifest["dist"].get("integrity").is_none());
        assert!(std::ptr::eq(
            pinned.packument().unwrap(),
            unpinned.packument().unwrap()
        ));
        assert!(unpinned.manifest().unwrap().get("_integrity").is_none());
        let dest = tempfile::tempdir().unwrap();
        let result = pinned.extract(dest.path());
        if valid {
            assert_eq!(
                result.unwrap(),
                json!({"resolved":f.resolved,"integrity":f.sri,"from":"no-integrity@*"})
            );
            let file = std::fs::read(dest.path().join("package.json")).unwrap();
            let pkg: Value = serde_json::from_slice(&file).unwrap();
            assert_eq!(pkg, json!({"name":name,"version":"1.2.3"}));
        } else {
            let err = result.unwrap_err();
            assert!(err.contains("EINTEGRITY"), "{err}");
            assert_eq!(std::fs::read_dir(dest.path()).unwrap().count(), 0);
        }
        f.server.join().unwrap();
    }
}

#[test]
fn lock_pin_cannot_replace_invalid_or_signed_registry_metadata() {
    for mode in ["null", "invalid", "bad-shasum", "verify", "weak"] {
        let f = fixture("abbrev", "1.1.1", ABBREV, false, &[], |pack| {
            let dist = &mut pack["versions"]["1.1.1"]["dist"];
            dist.as_object_mut().unwrap().shift_remove("integrity");
            match mode {
                "null" => dist["integrity"] = Value::Null,
                "invalid" => dist["integrity"] = "sha512-invalid".into(),
                "bad-shasum" => dist["shasum"] = "invalid".into(),
                _ => {}
            }
        });
        let pin = if mode == "weak" {
            from_data(ABBREV, "sha1").unwrap().to_string()
        } else {
            f.sri.clone()
        };
        let mut source = RegistryFetcher::new(&f.config, "abbrev", "*", Some(&pin)).unwrap();
        if mode == "verify" {
            source = source.with_verification(&[]);
        }
        assert!(source.manifest().is_err(), "{mode}");
        assert!(source.signature_failure().is_none());
        f.server.join().unwrap();
    }
}

// npm/pacote test/registry.js:487. Inspection cannot authorize extraction.
#[test]
fn inspection_reports_the_listed_identity_without_authorizing_resolution() {
    let f = fixture("victim", "1.0.0", ABBREV, false, &[], |pack| {
        pack["versions"]["1.0.0"] = signed_manifest();
        pack["versions"]["1.0.0"]["_attestationBundles"] = json!(["untrusted"]);
    });
    let cache = modpkg_pacote::registry::PackumentCache::new(&f.config);
    let mut source = cache.fetcher("victim", "1.0.0", None).unwrap();
    let record = source.inspect_manifest().unwrap();
    assert_eq!(record["_id"], "@isaacs/namespace-test@1.0.0");
    assert!(record.get("_attestationBundles").is_none());
    assert_eq!(source.resolve().unwrap_err(), "EMANIFESTMISMATCH: victim");
    assert_eq!(source.tarball().unwrap_err(), "EMANIFESTMISMATCH: victim");
    let mut pinned = cache.fetcher("victim", "1.0.0", Some(&f.sri)).unwrap();
    assert_eq!(
        pinned.inspect_manifest().unwrap_err(),
        "EMANIFESTMISMATCH: victim"
    );
    f.server.join().unwrap();
}
