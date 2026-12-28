//! Search receives literal npm operands after nopt has stopped parsing options.
#[path = "support/registry.rs"]
mod registry;
use serde_json::{Value, json};
use std::{fs, net::TcpListener, process::Command};

fn search(mut cmd: Command, flags: &[&str], query: &str, objects: &Value) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    fs::write(
        root.join(".npmrc"),
        format!("registry=http://{address}/\nfetch-retries=0\nfetch-timeout=3000\n"),
    )
    .unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();
    let request = registry::serve(server, vec![("200 OK", json!({"objects": objects}))]);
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
    let out = cmd
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_userconfig", root.join("user.npmrc"))
        .env("npm_config_globalconfig", root.join("global.npmrc"))
        .env("npm_config_update_notifier", "false")
        .args(flags)
        .output()
        .unwrap();
    assert!(out.status.success(), "{flags:?}: {out:?}");
    let headers = request.join().unwrap().remove(0).0;
    assert!(headers.starts_with("GET /-/v1/search?"), "{headers}");
    let path = headers.split_ascii_whitespace().nth(1).unwrap();
    let url = url::Url::parse(&format!("http://{address}{path}")).unwrap();
    let params = url
        .query_pairs()
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(params["text"], query);
    assert_eq!(params["size"], "3");
    String::from_utf8(out.stdout).unwrap()
}

fn compare(flags: &[&str], query: &str, expected: &str) {
    compare_results(flags, query, expected, &json!([]));
}

fn compare_results(flags: &[&str], query: &str, expected: &str, objects: &Value) {
    let actual = search(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        flags,
        query,
        objects,
    );
    assert_eq!(actual, expected);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, search(npm, flags, query, objects));
    }
}

#[test]
fn search_keeps_literal_short_and_long_flags_in_the_query() {
    compare(
        &[
            "search",
            "--searchlimit=3",
            "MiXeD",
            "--",
            "-p",
            "-l",
            "--json",
            "--searchlimit=7",
        ],
        "mixed -p -l --json --searchlimit=7",
        "No matches found for \"MiXeD\" \"-p\" \"-l\" \"--json\" \"--searchlimit=7\"\n",
    );
}

#[test]
fn search_alias_preserves_only_the_first_boundary_and_prior_parseable_option() {
    compare(
        &[
            "find",
            "-p",
            "--searchlimit=3",
            "--",
            "--no-parseable",
            "--",
            "Term",
        ],
        "--no-parseable -- term",
        "",
    );
}

#[test]
fn search_exclusion_matches_trimmed_fields_before_keyword_formatting() {
    let objects = json!([
        {"package":{"name":"demo","version":"1.0.0","maintainers":[]}},
        {"package":{"name":"other","version":"2.0.0","maintainers":[{"username":" user "}],
                    "keywords":"foo,bar"}}
    ]);
    compare_results(
        &[
            "search",
            "--searchlimit=3",
            "--searchexclude=/^demo$/ /user.foo,bar$/",
            "Query",
        ],
        "query",
        "No matches found for \"Query\"\n",
        &objects,
    );
}

#[test]
fn search_color_true_respects_piped_stdout() {
    let objects = json!([
        {"package":{"name":"demo","version":"1.0.0","maintainers":[{"username":"user"}]}}
    ]);
    compare_results(
        &["search", "--searchlimit=3", "demo", "--color"],
        "demo",
        "demo\nVersion 1.0.0 published prehistoric by ???\nMaintainers: user\nhttps://npm.im/demo\n\n",
        &objects,
    );
}
