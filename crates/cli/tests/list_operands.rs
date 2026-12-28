//! Read-only registry and cache lists must preserve specs after --.
#[path = "support/registry.rs"]
mod registry;
use serde_json::json;
use std::{fs, net::TcpListener, path::Path, process::Command};

fn seed(cache: &Path, name: &str) {
    use modpkg_cacache::entry_index::{HTTP_KEY, bucket_path};
    use modpkg_ssri::{Integrity, from_data};

    let url = format!("https://registry.example.invalid/{name}");
    let key = format!("{HTTP_KEY}{url}");
    let payload = json!({"name":name, "versions":{}}).to_string();
    let sri = from_data(payload.as_bytes(), "sha512").unwrap().to_string();
    let entry = json!({"key":key,"integrity":sri,"size":payload.len(),
        "metadata":{"url":url,"reqHeaders":{},"resHeaders":{}}})
    .to_string();
    let hash = from_data(entry.as_bytes(), "sha1").unwrap().hex_digest();
    let path = bucket_path(cache, &key).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("\n{hash}\t{entry}")).unwrap();
    modpkg_cacache::write(cache, &Integrity::parse(&sri).unwrap(), payload.as_bytes()).unwrap();
}

fn invoke(mut cmd: Command, args: &[&str]) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let cache = root.join("cache");
    let (replies, path) = match args[0] {
        "owner" => (
            vec![(
                "200 OK",
                json!({
                    "name":"demo", "maintainers":[{"name":"maintainer","email":"test@example.invalid"}]
                }),
            )],
            "/demo",
        ),
        "dist-tag" => (
            vec![("200 OK", json!({"latest":"1.0.0"}))],
            "/-/package/demo/dist-tags",
        ),
        "cache" => {
            for name in ["--force", "other"] {
                seed(&cache.join("_cacache"), name);
            }
            (vec![], "")
        }
        _ => unreachable!(),
    };
    let worker = registry::serve(server, replies);
    fs::write(
        root.join(".npmrc"),
        format!("registry=http://{address}/\nfetch-retries=0\nfetch-timeout=3000\n"),
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","version":"1.0.0"}"#,
    )
    .unwrap();
    cmd.current_dir(root).env_clear();
    for key in [
        "PATH",
        "SystemRoot",
        "COMSPEC",
        "PATHEXT",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let result = cmd
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_cache", cache)
        .env("npm_config_userconfig", root.join("user.npmrc"))
        .env("npm_config_globalconfig", root.join("global.npmrc"))
        .env("npm_config_update_notifier", "false")
        .args(args)
        .output()
        .unwrap();
    if args[0] == "cache" {
        assert_eq!(result.status.code(), Some(1));
        let err = String::from_utf8(result.stderr).unwrap();
        assert!(
            err.contains("EUSAGE") && err.contains("Cannot list cache keys for a tagged package."),
            "{err}"
        );
        assert!(result.stdout.is_empty());
        return String::new();
    }
    assert!(result.status.success(), "{args:?}: {result:?}");
    for (request, _) in worker.join().unwrap() {
        assert!(request == format!("GET {path}"), "{request}");
    }
    String::from_utf8(result.stdout).unwrap()
}

fn compare(args: &[&str], expected: &str) {
    let actual = invoke(Command::new(env!("CARGO_BIN_EXE_mod")), args);
    assert_eq!(actual, expected);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, invoke(npm, args), "{args:?}");
    }
}

#[test]
fn owner_list_reads_explicit_package_after_separator() {
    compare(
        &["owner", "ls", "--", "demo"],
        "maintainer <test@example.invalid>\n",
    );
}

#[test]
fn dist_tag_list_reads_explicit_package_after_separator() {
    compare(&["dist-tag", "ls", "--", "demo"], "latest: 1.0.0\n");
}

#[test]
fn cache_list_rejects_literal_force_as_a_tag() {
    compare(&["cache", "ls", "--offline", "--", "--force"], "");
}
