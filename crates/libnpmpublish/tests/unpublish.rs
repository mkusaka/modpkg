//! npm/cli workspaces/libnpmpublish/test/unpublish.js.
#[path = "../../cli/tests/support/registry.rs"]
mod registry;
use modpkg_config::Config;
use modpkg_libnpmpublish::unpublish;
use modpkg_npm_package_arg::npa;
use serde_json::{Value, json};
use std::net::TcpListener;

type Calls = Vec<(String, Value)>;

fn run(
    spec: &str,
    prefix: &str,
    replies: Vec<(&'static str, Value)>,
) -> (Result<usize, String>, Calls) {
    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/{prefix}", listener.local_addr().unwrap());
    let cfg = Config::load_from(
        root.path(),
        &Default::default(),
        &[
            ("registry".into(), url.clone()),
            ("fetch-retries".into(), "0".into()),
            (
                "userconfig".into(),
                root.path().join("npmrc").display().to_string(),
            ),
        ]
        .into(),
        None,
    )
    .unwrap();
    let server = registry::serve(
        listener,
        replies
            .into_iter()
            .map(|(status, body)| {
                (
                    status,
                    serde_json::from_str(&body.to_string().replace("REGISTRY/", &url)).unwrap(),
                )
            })
            .collect(),
    );
    let spec = npa(spec, root.path()).unwrap();
    let result = unpublish(&spec, &url, &cfg, true, false);
    (result, server.join().unwrap())
}

fn whole(spec: &str, name: &str, path: &str) {
    let doc = json!({"name":name,"_rev":"1-old","versions":{"1.0.0":{}}});
    let (result, calls) = run(spec, "", vec![("200 OK", doc), ("200 OK", json!({}))]);
    assert_eq!(result, Ok(1));
    assert_eq!(calls[0].0, format!("GET /{path}?write=true"));
    assert_eq!(calls[1].0, format!("DELETE /{path}/-rev/1-old"));
}
#[test]
fn no_scope() {
    whole("pkg", "pkg", "pkg");
}
#[test]
fn scoped() {
    whole("@npmcli/pkg", "@npmcli/pkg", "@npmcli%2fpkg");
}
#[test]
fn last_version() {
    whole("pkg@1.0.0", "pkg", "pkg");
}

fn one(prefix: &str, latest: &str) {
    let doc = json!({"name":"pkg","_rev":"1-old","versions":{"1.0.0":{},"1.0.1":{"dist":{"tarball":"REGISTRY/pkg/-/pkg-1.0.1.tgz"}}},"dist-tags":{"latest":latest,"stable":"1.0.0"}});
    let expected = json!({"name":"pkg","_rev":"1-old","versions":{"1.0.0":{}},"dist-tags":{"latest":"1.0.0","stable":"1.0.0"}});
    let mut updated = expected.clone();
    updated["_rev"] = json!("2-new");
    let (result, calls) = run(
        "pkg@1.0.1",
        prefix,
        vec![
            ("200 OK", doc),
            ("200 OK", json!({})),
            ("200 OK", updated),
            ("200 OK", json!({})),
        ],
    );
    assert_eq!(result, Ok(2));
    assert_eq!(calls[0].0, format!("GET /{prefix}pkg?write=true"));
    assert_eq!(calls[1], (format!("PUT /{prefix}pkg/-rev/1-old"), expected));
    assert_eq!(calls[2].0, calls[0].0);
    assert_eq!(
        calls[3].0,
        format!("DELETE /{prefix}pkg/-/pkg-1.0.1.tgz/-rev/2-new")
    );
}
#[test]
fn specific() {
    one("", "1.0.1");
}
#[test]
fn pathname() {
    one("custom/npm/", "1.0.1");
}
#[test]
fn keep_latest() {
    one("", "1.0.0");
}
#[test]
fn absent() {
    let (ret, calls) = run("@npmcli/pkg", "", vec![("404 Not Found", json!({}))]);
    assert_eq!(ret, Ok(0));
    assert_eq!(calls[0].0, "GET /@npmcli%2fpkg?write=true");
}
#[test]
fn server_error() {
    let (ret, _) = run(
        "@npmcli/pkg",
        "",
        vec![("500 Internal Server Error", json!({}))],
    );
    assert!(ret.unwrap_err().starts_with("E500:"));
}
#[test]
fn missing_version() {
    let (ret, calls) = run(
        "pkg@1.0.1",
        "",
        vec![("200 OK", json!({"name":"pkg","versions":{"1.0.0":{}}}))],
    );
    assert_eq!(ret, Ok(1));
    assert_eq!(calls.len(), 1);
}
