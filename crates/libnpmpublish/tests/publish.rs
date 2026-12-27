//! npm/cli workspaces/libnpmpublish/test/publish.js
#[path = "../../cli/tests/support/registry.rs"]
mod registry;
use modpkg_config::Config;
use modpkg_libnpmpublish::{Options, publish};
use serde_json::json;
use std::net::TcpListener;

#[test]
fn stage_id() {
    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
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
    std::fs::write(root.path().join("package.json"),json!({
        "name":"@npmcli/libnpmpublish-test","version":"1.0.0","description":"test libnpmpublish package"
    }).to_string()).unwrap();
    let server = registry::serve(
        listener,
        vec![
            ("404 Not Found", json!({})),
            ("201 Created", json!({"stageId":"test-stage-id"})),
        ],
    );
    let opts = Options {
        stage: true,
        ignore_scripts: true,
        ..Default::default()
    };
    let report = publish(root.path(), &opts, &[], Some((&url, &cfg))).unwrap();
    let calls = server.join().unwrap();
    assert_eq!(
        calls[1].0,
        "POST /-/stage/package/@npmcli%2flibnpmpublish-test"
    );
    assert_eq!(calls[1].1["name"], "@npmcli/libnpmpublish-test");
    assert_eq!(report.contents["stageId"], "test-stage-id");
}
