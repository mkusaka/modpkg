//! Port of libnpmpublish/test/unpublish.js, with an isolated registry.
#[path = "support/registry.rs"]
mod registry;
use serde_json::{Value, json};
use std::{
    net::TcpListener,
    process::{Command, Output},
};

fn invoke(args: &[&str], replies: Vec<Value>) -> (Output, Vec<(String, Value)>) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/npm/", listener.local_addr().unwrap());
    let replies = replies
        .into_iter()
        .map(|reply| {
            let text = reply.to_string().replace("REGISTRY/", &url);
            ("200 OK", serde_json::from_str(&text).unwrap())
        })
        .collect();
    let server = registry::serve(listener, replies);
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_userconfig", root.join("user.npmrc"))
        .args(["unpublish", "--registry", &url, "--fetch-retries=0"])
        .args(args)
        .output()
        .unwrap();
    (out, server.join().unwrap())
}

fn pkg() -> Value {
    json!({"name":"@org/pkg","_id":"@org/pkg","_rev":"1-old","_attachments":{"file":"stub"},"_revisions":{},
        "versions":{"1.9.0":{},"1.10.0":{},"2.0.0":{"dist":{"tarball":"REGISTRY/@org/pkg/-/pkg-2.0.0.tgz"}}},
        "dist-tags":{"latest":"2.0.0","stable":"2.0.0","legacy":"1.9.0"}})
}

#[test]
fn remove_one_version_and_update_tags_in_semver_order() {
    let (out, req) = invoke(
        &["@org/pkg@2.0.0"],
        vec![
            pkg(),
            pkg(),
            json!({}),
            json!({"name":"@org/pkg","_rev":"2-new","versions":{"1.10.0":{}}}),
            json!({}),
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "- @org/pkg@2.0.0"
    );
    assert_eq!(req[0].0, "GET /npm/@org%2fpkg?write=true");
    assert_eq!(req[1].0, req[0].0);
    assert_eq!(req[2].0, "PUT /npm/@org%2fpkg/-rev/1-old");
    let body = &req[2].1;
    assert_eq!(
        body["dist-tags"],
        json!({"legacy":"1.9.0","latest":"1.10.0"})
    );
    assert_eq!(body["versions"], json!({"1.9.0":{},"1.10.0":{}}));
    for field in ["_revisions", "_attachments"] {
        assert!(body.get(field).is_none())
    }
    assert_eq!(req[3].0, req[0].0);
    assert_eq!(req[4].0, "DELETE /npm/@org/pkg/-/pkg-2.0.0.tgz/-rev/2-new");
}

#[test]
fn force_and_version_guards() {
    let doc = json!({"name":"one","_rev":"22-a","versions":{"1.2.3":{}}});
    assert!(!invoke(&["one"], vec![]).0.status.success());
    assert!(!invoke(&["one@1.2.3"], vec![doc.clone()]).0.status.success());
    let (out, req) = invoke(&["one@1.2.4"], vec![doc.clone()]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(req.len(), 1);
    for spec in ["one", "one@*", "one@1.2.3"] {
        let (out, req) = invoke(
            &[spec, "--force"],
            vec![doc.clone(), doc.clone(), json!({})],
        );
        assert!(out.status.success(), "{out:?}");
        assert_eq!(req[1].0, req[0].0);
        assert_eq!(req[2].0, "DELETE /npm/one/-rev/22-a");
    }
}

#[test]
fn refuses_wrong_identity_revision_or_attachment() {
    for (path, bad) in [
        ("/name", "other"),
        ("/_rev", "../wrong"),
        ("/versions/2.0.0/dist/tarball", "REGISTRY/-/user/token"),
        (
            "/versions/2.0.0/dist/tarball",
            "https://invalid.invalid/other.tgz",
        ),
    ] {
        let mut doc = pkg();
        *doc.pointer_mut(path).unwrap() = bad.into();
        let (out, req) = invoke(&["@org/pkg@2.0.0"], vec![doc]);
        assert!(!out.status.success());
        assert_eq!(req.len(), 1);
        assert!(!String::from_utf8_lossy(&out.stderr).contains("registry request failed"));
    }
}

#[test]
fn concurrent_republish_keeps_attachment() {
    let mut updated = pkg();
    updated["_rev"] = "2-new".into();
    let (out, req) = invoke(&["@org/pkg@2.0.0"], vec![pkg(), pkg(), json!({}), updated]);
    assert!(!out.status.success());
    assert_eq!(req.len(), 4);
    assert!(String::from_utf8_lossy(&out.stderr).contains("tarball deletion incomplete"));
}

#[test]
fn implicit_registry_never_authorizes_delete() {
    let temp = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(temp.path())
        .env(
            "npm_config_registry",
            format!("http://{}/", listener.local_addr().unwrap()),
        )
        .args(["unpublish", "one@1.2.3", "--force"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--registry"));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
