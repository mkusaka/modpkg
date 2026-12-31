//! npm/cli test/lib/commands/cache.js with isolated cache stores and its TAP snapshots.
use modpkg_cacache::{
    entry_index::{self, HTTP_KEY},
    put,
};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command, sync::LazyLock};
static DATA: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("fixtures/cache.json")).unwrap());
fn command(d: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_mod"));
    c.current_dir(d)
        .env("HOME", d)
        .env("USERPROFILE", d)
        .env("npm_config_offline", "true")
        .env("npm_config_cache", d.join("cache"));
    c
}
fn strings(v: &Value) -> impl Iterator<Item = &str> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|s| s.as_str().unwrap())
}
fn case(site: &str) {
    let test = &DATA[site];
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("cache/_cacache");
    for dir in strings(&test["dirs"]) {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    for (k, v) in test["files"].as_object().into_iter().flatten() {
        fs::write(root.join(k), v.to_string()).unwrap();
    }
    if let Some(link) = test["link"].as_array() {
        let (path, target) = (
            root.join(link[0].as_str().unwrap()),
            link[1].as_str().unwrap(),
        );
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, path).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(target.replace('/', "\\"), path).unwrap();
    }
    for (k, v) in test["entries"].as_object().into_iter().flatten() {
        put(
            &cache,
            k,
            v.as_str().unwrap().as_bytes(),
            Default::default(),
        )
        .unwrap();
    }
    let slash = |s: &str| s.replace('\\', "/").replace("//?/", "");
    let mut output = String::new();
    for step in test["steps"].as_array().unwrap() {
        let result = command(root).args(strings(&step["args"])).output().unwrap();
        if let Some(err) = step["error"].as_str() {
            assert!(!result.status.success());
            assert!(
                String::from_utf8_lossy(&result.stderr).contains(err),
                "{result:?}"
            );
        } else {
            assert!(result.status.success(), "{result:?}");
        }
        let text = String::from_utf8(result.stdout).unwrap();
        output.push_str(&slash(&text).replace(&slash(&root.display().to_string()), "{CWD}"));
        for name in strings(&step["exists"]) {
            assert!(root.join(name).exists(), "{name}");
        }
        for name in strings(&step["absent"]) {
            assert!(!root.join(name).exists(), "{name}");
        }
        if matches!(site, "271" | "277") {
            assert!(
                output.starts_with("Cache verified and compressed (~"),
                "{output}"
            );
            let seconds = output
                .lines()
                .last()
                .unwrap()
                .strip_prefix("Finished in ")
                .unwrap()
                .strip_suffix('s')
                .unwrap();
            assert!(seconds.parse::<f64>().unwrap() >= 0.);
            output = format!(
                "Cache verified and compressed ({{PATH}})\n{}\nFinished in xxxs",
                output
                    .lines()
                    .skip(1)
                    .take(2)
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        }
        if let Some(expected) = step["expected"].as_str() {
            assert_eq!(output.trim_end(), expected);
        }
    }
    if site == "265" {
        assert!(output.is_empty());
    }
    if site == "254" {
        for key in test["entries"].as_object().unwrap().keys() {
            assert_eq!(
                entry_index::get(&cache, key).is_ok(),
                !key.ends_with(".tgz")
            );
        }
    }
}
fn completion() {
    let tmp = tempfile::tempdir().unwrap();
    for action in ["", "clean", "verify", "add"] {
        let mut cmd = command(tmp.path());
        cmd.args(["completion", "--", "mod", "cache"]);
        if !action.is_empty() {
            cmd.arg(action);
        }
        let out = cmd
            .arg("")
            .env("COMP_CWORD", if action.is_empty() { "2" } else { "3" })
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            if action.is_empty() {
                "add\nclean\nverify\nls\nnpx\n"
            } else {
                ""
            }
        );
    }
}
fn add(specs: &[&str]) {
    use std::{
        io::{BufRead, BufReader, Write},
        net::{TcpListener, TcpStream},
    };
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("cache/_cacache");
    let packages = &["test-package", "test-package-two"][..specs.len()];
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = server.local_addr().unwrap();
    let registry = format!("http://{addr}/");
    let mut responses = std::collections::HashMap::new();
    for name in packages {
        let bytes = b"test data".to_vec();
        let integrity = modpkg_ssri::from_data(&bytes, "sha512")
            .unwrap()
            .to_string();
        let path = format!("{name}/-/{name}-1.0.0.tgz");
        let manifest = json!({"name":name,"dist-tags":{"latest":"1.0.0"},"versions":{"1.0.0":{"name":name,"version":"1.0.0","dist":{"integrity":integrity,"tarball":format!("{registry}{path}")}}}});
        responses.insert(path, bytes);
        responses.insert(name.to_string(), manifest.to_string().into_bytes());
    }
    let worker = std::thread::spawn(move || {
        for connection in server.incoming() {
            let mut stream = connection.unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            let mut lines = BufReader::new(&stream).lines();
            let Some(line) = lines.next() else { break };
            let line = line.unwrap();
            let path = line
                .split_whitespace()
                .nth(1)
                .unwrap()
                .trim_start_matches('/');
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            let data = &responses[path];
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                data.len()
            )
            .unwrap();
            stream.write_all(data).unwrap();
        }
        responses
    });
    let out = command(root)
        .env("npm_config_offline", "false")
        .env("NO_PROXY", "*")
        .args(["cache", "add", "--registry", &registry, "--fetch-retries=0"])
        .args(specs)
        .output()
        .unwrap();
    drop(TcpStream::connect(addr).unwrap());
    let responses = worker.join().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty());
    for (path, bytes) in &responses {
        assert_eq!(
            &entry_index::get(&cache, &format!("{HTTP_KEY}{registry}{path}")).unwrap(),
            bytes
        );
    }
    for spec in specs {
        if let Some((alias, _)) = spec.split_once("@npm:") {
            assert!(
                entry_index::find(&cache, &format!("{HTTP_KEY}{registry}{alias}"))
                    .unwrap()
                    .is_none()
            );
        }
    }
    // The server has stopped. Both the manifest and tarball must be reusable.
    let out = command(root)
        .args(["cache", "add", "--registry", &registry, "--fetch-retries=0"])
        .args(specs)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty());
    let out = command(root)
        .args(["cache", "rm", &format!("{HTTP_KEY}{registry}test-package")])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(
        entry_index::find(&cache, &format!("{HTTP_KEY}{registry}test-package"))
            .unwrap()
            .is_none()
    );
}
#[test]
fn cache_32_cache_no_args() {
    case("32");
}

#[test]
fn cache_41_cache_clean() {
    case("41");
}

#[test]
fn cache_50_cache_clean_force() {
    case("50");
}

#[test]
fn cache_60_cache_add_no_arg() {
    case("60");
}

#[test]
fn cache_72_cache_add_single_pkg() {
    add(&["test-package"]);
}

#[test]
fn cache_100_cache_add_multiple_pkgs() {
    add(&["test-package", "test-package-two"]);
}

#[test]
fn cache_add_aliases_use_target_keys_and_replay_offline() {
    add(&[
        "local@npm:test-package@^1",
        "other@npm:test-package-two@latest",
    ]);
}

#[test]
fn cache_135_cache_ls() {
    case("135");
}

#[test]
fn cache_149_cache_ls_pkgs() {
    case("149");
}

#[test]
fn cache_172_cache_ls_special() {
    case("172");
}

#[test]
fn cache_187_cache_ls_nonpublic_registry() {
    case("187");
}

#[test]
fn cache_204_cache_ls_tagged() {
    case("204");
}

#[test]
fn cache_213_cache_ls_scoped_and_scoped_slash() {
    case("213");
}

#[test]
fn cache_229_cache_ls_corrupted() {
    case("229");
}

#[test]
fn cache_243_cache_ls_missing_packument_version_not_an_object() {
    case("243");
}

#[test]
fn cache_254_cache_rm() {
    case("254");
}

#[test]
fn cache_265_cache_rm_unfound() {
    case("265");
}

#[test]
fn cache_271_cache_verify() {
    case("271");
}

#[test]
fn cache_277_cache_verify_as_part_of_home() {
    case("277");
}

#[test]
fn cache_313_cache_completion() {
    completion();
}

#[test]
fn cache_329_cache_npx_ls_empty_cache() {
    case("329");
}

#[test]
fn cache_335_cache_npx_ls_some_entries() {
    case("335");
}

#[test]
fn cache_359_cache_npx_info_valid_and_invalid_entry() {
    case("359");
}

#[test]
fn cache_388_cache_npx_rm_remove_single_entry() {
    case("388");
}

#[test]
fn cache_410_cache_npx_rm_removing_all_without_force_fails() {
    case("410");
}

#[test]
fn cache_432_cache_npx_rm_removing_all_with_force_works() {
    case("432");
}

#[test]
fn cache_457_cache_npx_rm_removing_more_than_1_less_than_all_entries() {
    case("457");
}

#[test]
fn cache_501_cache_npx_should_throw_usage_error() {
    case("501");
}

#[test]
fn cache_510_cache_npx_should_throw_usage_error_for_invalid_key() {
    case("510");
}

#[test]
fn cache_523_cache_npx_ls_entry_with_unknown_package() {
    case("523");
}

#[test]
fn cache_543_cache_npx_info_should_throw_usage_error_when_no_keys_are_provided() {
    case("543");
}

#[test]
fn cache_552_cache_npx_info_valid_entry_with_npx_packages() {
    case("552");
}

#[test]
fn cache_589_cache_npx_info_valid_entry_with_dependencies() {
    case("589");
}

#[test]
fn cache_628_cache_npx_info_valid_entry_with_npx_directory_package() {
    case("628");
}

#[test]
fn cache_665_cache_npx_info_valid_entry_with_a_link_dependency() {
    case("665");
}

#[test]
fn ambiguous_or_partial_npx_selections_do_not_remove_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("cache/_npx");
    for id in ["abcd", "abce"] {
        fs::create_dir_all(root.join(id)).unwrap();
    }
    for selection in [vec!["abc"], vec!["abcd", "missing"], vec!["../outside"]] {
        let out = command(tmp.path())
            .args(["cache", "npx", "rm"])
            .args(selection)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(root.join("abcd").exists() && root.join("abce").exists());
    }
    let out = command(tmp.path())
        .args(["cache", "npx", "rm", "abcd"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let out = command(tmp.path())
        .args(["cache", "npx", "rm", "ab"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(!root.join("abcd").exists() && !root.join("abce").exists());
}

#[test]
fn cache_removal_does_not_follow_directory_links() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let outside = root.join("outside");
    fs::create_dir_all(outside.join("safe")).unwrap();
    fs::create_dir(root.join("cache")).unwrap();
    for (store, args) in [
        ("_npx", vec!["npx", "rm", "safe"]),
        ("_cacache", vec!["clean", "--force"]),
    ] {
        let path = root.join("cache").join(store);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, path).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&outside, path).unwrap();
        let out = command(root).arg("cache").args(args).output().unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert!(outside.join("safe").exists());
    }
}

#[test]
fn cache_ls_does_not_confuse_scoped_tarballs_with_bare_packages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("cache/_cacache");
    let base = format!("{HTTP_KEY}https://registry.example.org");
    let bare = format!("{base}/foo/-/foo-1.0.0.tgz");
    let scoped = format!("{base}/@team/foo/-/foo-1.0.0.tgz");
    let custom = format!("{base}/repo/foo/-/foo-1.0.0.tgz");
    for key in [&bare, &scoped, &custom] {
        put(&cache, key, b"fixture", Default::default()).unwrap();
    }
    let run = |spec: &str, flags: &[&str]| {
        let args = ["cache", "ls", spec];
        let out = command(root).args(args).args(flags).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let reference = Command::new("node")
                .current_dir(root)
                .env("HOME", root)
                .env("npm_config_cache", root.join("cache"))
                .env("npm_config_offline", "true")
                .env("npm_config_update_notifier", "false")
                .arg(oracle)
                .args(args)
                .args(flags)
                .output()
                .unwrap();
            assert!(reference.status.success(), "{reference:?}");
            assert_eq!(out.stdout, reference.stdout, "{spec}");
        }
        String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n")
    };
    let list = |spec: &str| run(spec, &[]);
    assert_eq!(list("foo"), format!("{bare}\n"));
    assert!(list("@team/foo").is_empty());
    assert!(run("@team/foo", &["--json"]).is_empty());

    let key = format!("{base}/@team%2ffoo");
    let url = scoped.strip_prefix(HTTP_KEY).unwrap();
    let data = json!({"versions":{"1.0.0":{"dist":{"tarball":url}}}});
    put(
        &cache,
        &key,
        data.to_string().as_bytes(),
        Default::default(),
    )
    .unwrap();
    assert_eq!(list("@team/foo@^1"), format!("{scoped}\n{key}\n"));
    assert_eq!(run("@team/foo@^1", &["--json"]), list("@team/foo@^1"));
    assert_eq!(list("@team/foo@^2"), format!("{key}\n"));
    // json-parse-even-better-errors accepts a BOM. The lookup interpolates
    // dist.tarball into a cache key before checking for exact membership.
    let data = json!({"versions":{"1.0.0":{"dist":{"tarball":[url]}}}});
    let encoded = format!("\u{feff}{data}");
    put(&cache, &key, encoded.as_bytes(), Default::default()).unwrap();
    assert_eq!(list("@team/foo@^1"), format!("{scoped}\n{key}\n"));
    assert_eq!(list("foo"), format!("{bare}\n"));
}

#[test]
fn separated_false_never_forces_cache_cleanup() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache/_cacache");
    fs::create_dir_all(&cache).unwrap();
    let marker = cache.join("retained");
    fs::write(&marker, "existing data").unwrap();
    for flags in [
        &["--force", "false"][..],
        &["-f", "false"],
        &["--force", "--no-force", "true"],
    ] {
        let out = command(tmp.path())
            .args(["cache", "clean"])
            .args(flags)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("--force"));
        assert_eq!(fs::read_to_string(&marker).unwrap(), "existing data");
    }
}

#[test]
fn cache_usage_errors_preserve_the_npx_store_and_show_the_full_reference() {
    let tmp = tempfile::tempdir().unwrap();
    let entry = tmp.path().join("cache/_npx/abc123");
    fs::create_dir_all(&entry).unwrap();
    for (args, prefix) in [
        (&[][..], ""),
        (&["list"], ""),
        (&["add"], "First argument to `add` is required\n\n"),
        (
            &["ls", "example@latest"],
            "Cannot list cache keys for a tagged package.\n\n",
        ),
        (&["npx"], ""),
        (&["npx", "info"], ""),
        (&["npx", "info", "missing"], "Invalid npx key missing\n\n"),
        (
            &["npx", "rm"],
            "Please use --force to remove entire npx cache\n\n",
        ),
    ] {
        let out = command(tmp.path())
            .arg("cache")
            .args(args)
            .args(["--silent", "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
        assert!(out.stderr.is_empty(), "{args:?}: {out:?}");
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        let error = &result["error"];
        assert_eq!(error["code"], "EUSAGE");
        assert_eq!(error["detail"], "");
        let summary = error["summary"].as_str().unwrap();
        assert!(
            summary.starts_with(&format!(
                "{prefix}Manipulates packages and npx cache\n\nUsage:\nmod cache add "
            )),
            "{summary}"
        );
        assert!(summary.ends_with("Run \"mod help cache\" for more info"));
        assert!(entry.is_dir());
    }
}

#[test]
fn cache_clean_preserves_data_and_respects_the_warning_level() {
    let tmp = tempfile::tempdir().unwrap();
    let existing = tmp.path().join("cache/_cacache/marker");
    fs::create_dir_all(existing.parent().unwrap()).unwrap();
    fs::write(&existing, b"retained").unwrap();
    for option in ["--silent", "--loglevel=error", "--loglevel=warn"] {
        let out = command(tmp.path())
            .args(["cache", "clean", "missing", option])
            .output()
            .unwrap();
        assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
        assert_eq!(out.stderr.is_empty(), option != "--loglevel=warn");
    }
    let out = command(tmp.path())
        .args(["cache", "clean", "--silent", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stderr.is_empty());
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    let error = &result["error"];
    assert!(error.get("code").is_none());
    let summary = error["summary"].as_str().unwrap();
    assert!(summary.contains("`mod cache verify`"));
    assert!(summary.ends_with("with --force."));
    assert_eq!(fs::read(&existing).unwrap(), b"retained");
}

// npm/cli 7acc3775 cache.js "cache npx ls: some entries" and
// "entry with unknown package", including Object.keys and Array.join.
#[test]
fn npx_listing_orders_index_keys_and_reads_bom_manifests() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("cache/_npx");
    for (id, pkg) in [
        ("b", json!({"_npx":{"packages":["tool@1"]}})),
        ("001", json!({})),
        ("10", json!({"_npx":false})),
        ("2", json!({"_npx":{"packages":["a",5,null,{},["p","q"]]}})),
    ] {
        let path = cache.join(id);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("package.json"), format!("\u{feff}{pkg}")).unwrap();
    }
    let out = command(root).args(["cache", "npx", "ls"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
        "2: a, 5, , [object Object], p,q\n10: (unknown)\n001: (unknown)\nb: tool@1\n"
    );

    // cache.js "cache npx rm: removing more than 1, less than all entries".
    // The preview enumerates the resolved keys once and leaves all entries.
    let out = command(root)
        .args(["cache", "npx", "rm", "--dry-run"])
        .args(["b", "10", "2", "10"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    let ids: Vec<_> = text
        .lines()
        .map(|line| {
            let path = line.strip_prefix("Removing npx key at ").unwrap();
            Path::new(path).file_name().unwrap().to_str().unwrap()
        })
        .collect();
    assert_eq!(ids, ["2", "10", "b"]);
    for id in ["b", "001", "10", "2"] {
        assert!(cache.join(id).join("package.json").is_file());
    }
}

#[test]
fn npx_listing_reports_malformed_request_metadata_without_removing_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("cache/_npx/abc123");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("package.json");
    for (npx, part) in [
        (json!({}), "properties of undefined"),
        (json!({"packages":null}), "properties of null"),
        (json!({"packages":5}), "join is not a function"),
    ] {
        let body = json!({"_npx":npx}).to_string();
        fs::write(&path, &body).unwrap();
        let out = command(root)
            .args(["cache", "npx", "ls", "--json"])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        let summary = report["error"]["summary"].as_str().unwrap();
        assert!(summary.contains(part), "{report}");
        assert_eq!(fs::read_to_string(&path).unwrap(), body);
    }
}

// npm/cli 7acc3775 test/lib/commands/cache.js "cache npx info: valid
// and invalid entry". The request list is iterated inside a per-key try.
#[test]
fn npx_info_distinguishes_missing_metadata_from_non_iterable_requests() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (id, npx) in [
        ("a", json!({})),
        ("b", json!({"packages":null})),
        ("c", json!({"packages":5})),
        ("d", json!({"packages":""})),
        ("e", json!(false)),
        ("f", json!({"packages":[]})),
    ] {
        let dir = root.join("cache/_npx").join(id);
        fs::create_dir_all(&dir).unwrap();
        let pkg = json!({"name":"demo","version":"1.0.0","_npx":npx});
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        let lock = json!({"lockfileVersion":3,"requires":true,"packages":{"":pkg}});
        fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
    }
    let out = command(root)
        .args(["cache", "npx", "info", "a", "b", "c", "d", "e", "f"])
        .arg("--no-color")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    let details = stdout
        .lines()
        .filter(|s| !s.is_empty() && !s.starts_with("location:"))
        .collect::<Vec<_>>();
    assert_eq!(
        details,
        [
            "invalid npx cache entry with key a",
            "invalid npx cache entry with key b",
            "invalid npx cache entry with key c",
            "valid npx cache entry with key d",
            "packages:",
            "valid npx cache entry with key e",
            "packages: (unknown)",
            "dependencies:",
            "valid npx cache entry with key f",
            "packages:",
        ]
    );
}

// npm/cli 7acc3775 cache.js searchCachePackage catches parse failures,
// but a null record throws when the requested version actually matches.
#[test]
fn cache_ls_distinguishes_null_records_from_invalid_json() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("cache/_cacache");
    let key = format!("{HTTP_KEY}https://registry.example.org/foo");
    let run = |body: &str, spec: &str| {
        put(&cache, &key, body.as_bytes(), Default::default()).unwrap();
        command(root)
            .args(["cache", "ls", spec, "--json"])
            .output()
            .unwrap()
    };
    let pack = r#"{"versions":{"1.0.0":null}}"#;
    for (body, field) in [("null", "versions"), (pack, "dist")] {
        let out = run(body, "foo@1");
        assert!(!out.status.success(), "{out:?}");
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        let summary = format!("Cannot read properties of null (reading '{field}')");
        assert_eq!(data["error"]["summary"], summary);
    }
    for body in ["not json", pack] {
        let out = run(body, "foo@2");
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), key);
    }
}

// npm/cli 7acc3775 test/lib/commands/cache.js:589 "cache npx info:
// valid entry with dependencies", extended to JavaScript key order.
#[test]
fn npx_info_enumerates_dependency_keys_before_looking_up_children() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let entry = root.join("cache/_npx/a");
    fs::create_dir_all(&entry).unwrap();
    let pkg = r#"{"dependencies":{"z":"1","10":"1","a":"1","2":"1"}}"#;
    let mut lock = json!({"lockfileVersion":3,"packages":{}});
    lock["packages"][""] = serde_json::from_str(pkg).unwrap();
    for name in ["z", "10", "a", "2"] {
        lock["packages"][format!("node_modules/{name}")] = json!({"version":"1.0.0"});
    }
    fs::write(entry.join("package-lock.json"), lock.to_string()).unwrap();
    let info = |manifest: &str| {
        fs::write(entry.join("package.json"), manifest).unwrap();
        let out = command(root)
            .args(["cache", "npx", "info", "a", "--no-color"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let stdout = info(pkg);
    let ids = stdout.lines().filter_map(|s| s.strip_prefix("- "));
    let expected = ["2@1.0.0", "10@1.0.0", "z@1.0.0", "a@1.0.0"];
    assert_eq!(ids.collect::<Vec<_>>(), expected);

    // npm/cli 7acc3775 cache.js npxInfo calls tree.children.get() for
    // both explicit package specs and old cache dependency names.
    let requested = info(r#"{"_npx":{"packages":["Z@1"]}}"#);
    assert!(requested.lines().any(|s| s == "- Z@1 (z@1.0.0)"), "{requested}");
    let inferred = info(r#"{"dependencies":{"A":"1"}}"#);
    assert!(inferred.lines().any(|s| s == "- a@1.0.0"), "{inferred}");
    for malformed in [r#"{"dependencies":["foo"]}"#, r#"{"dependencies":"x"}"#] {
        let stdout = info(malformed);
        assert!(stdout.starts_with("invalid npx cache entry with key a"));
    }
}

// npm/cli 7acc3775 test/lib/commands/cache.js "cache npx ls: entry with
// unknown package". Valid JSON without _npx differs from a parse failure.
#[test]
fn npx_ls_distinguishes_non_object_json_from_corrupt_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("cache/_npx");
    for (id, text) in [
        ("a", "null"),
        ("b", "true"),
        ("c", "42"),
        ("d", "[]"),
        ("e", r#""legacy""#),
        ("f", "["),
    ] {
        let dir = cache.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), text).unwrap();
        let lock = r#"{"lockfileVersion":3,"packages":{"":{"name":"app"}}}"#;
        fs::write(dir.join("package-lock.json"), lock).unwrap();
    }
    let out = command(root).args(["cache", "npx", "ls"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let expected = concat!(
        "a: (unknown)\nb: (unknown)\nc: (unknown)\n",
        "d: (unknown)\ne: (unknown)\nf: (empty/invalid)\n",
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(text.replace("\r\n", "\n"), expected);

    // npm/cli 7acc3775 cache.js npxInfo reads pkg._npx after loading
    // the virtual tree. null fails here while other primitives do not.
    let out = command(root)
        .args(["cache", "npx", "info", "a", "b", "c", "d", "e", "f"])
        .arg("--no-color")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    for key in ["a", "b", "c", "d", "e", "f"] {
        let status = if matches!(key, "a" | "f") {
            "invalid"
        } else {
            "valid"
        };
        let header = format!("{status} npx cache entry with key {key}");
        assert!(text.lines().any(|line| line == header), "{text}");
    }
    assert_eq!(text.matches("packages: (unknown)").count(), 4);
}

// npm/cli 7acc3775 test/lib/commands/cache.js "cache npx info: valid and
// invalid entry". #npxCache registers a key even if its path is a file.
#[test]
fn npx_inspection_reports_regular_files_as_invalid_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("cache/_npx");
    fs::create_dir_all(cache.join("empty")).unwrap();
    let file = cache.join("plain");
    fs::write(&file, "not a package").unwrap();
    let out = command(root).args(["cache", "npx", "ls"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    let expected = "empty: (empty/invalid)\nplain: (empty/invalid)\n";
    assert_eq!(text.replace("\r\n", "\n"), expected);

    let out = command(root)
        .args(["cache", "npx", "info", "pla", "--no-color"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with("invalid npx cache entry with key plain"));
    assert!(text.contains("location: "));
    assert_eq!(fs::read_to_string(file).unwrap(), "not a package");
}

// npm/cli 7acc3775 cache.js npxInfo uses npm.chalk. The color
// definition in workspaces/config distinguishes a TTY from "always".
#[test]
fn npx_info_only_forces_color_for_always_on_a_pipe() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("cache/_npx/abcd")).unwrap();
    for flag in ["--color", "--color=true", "--no-color", "--color=always"] {
        let out = command(root)
            .args(["cache", "npx", "info", "abcd", flag])
            .output()
            .unwrap();
        assert!(out.status.success(), "{flag}: {out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        if flag == "--color=always" {
            assert!(text.starts_with("\x1b[31minvalid\x1b[39m npx cache entry"));
            assert!(text.contains("\x1b[34mabcd\x1b[39m"));
        } else {
            assert!(!text.contains('\x1b'), "{flag}: {text:?}");
            assert!(text.starts_with("invalid npx cache entry with key abcd"));
        }
    }
}
