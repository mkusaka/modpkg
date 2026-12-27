//! npm/cli workspaces/libnpmpublish/test/publish.js.
use super::*;

fn metadata(name: &str, access: &str, npm: bool, patches: bool) {
    let mut manifest =
        json!({"name":name,"description":"test libnpmpublish package","version":"1.0.0"});
    if patches {
        manifest["patchedDependencies"] = json!({"lodash@4.17.21":"patches/lodash.patch"});
    }
    let opts = Options {
        npm_version: npm.then(|| "1.0.0-test".into()),
        node_version: Some("24.24.0".into()),
        access: (access != "default").then(|| access.into()),
        ..Default::default()
    };
    let (tag, level) = settings(Path::new("."), &manifest, &opts).unwrap();
    assert_eq!(level, access);
    let data = include_bytes!("../tests/npmcli-libnpmpublish-test-1.0.0.tgz");
    let archive = Archive {
        manifest,
        data: data.to_vec(),
        contents: json!({"shasum":"76b0bde442de8b240e3daec08cc6e6bcb7033875","integrity":"sha512-ul0uz6ZnJOH6/kc0iTOUZKhu9LXGlxitlHMfMRstYFeKgxNLM5OvmCiu+D3F7bGRJqiu2lUlPDHsGQnL/Uj2bw=="}),
    };
    let payload = build_metadata(
        &Url::parse("https://mock.reg/").unwrap(),
        &archive,
        &opts,
        &tag,
        &level,
    )
    .unwrap();
    let doc: Value = serde_json::from_slice(&payload).unwrap();
    let filename = format!("{name}-1.0.0.tgz");
    let mut version = json!({
        "name":name,"description":"test libnpmpublish package","version":"1.0.0","_id":format!("{name}@1.0.0"),
        "_nodeVersion":"24.24.0","dist":{"shasum":"76b0bde442de8b240e3daec08cc6e6bcb7033875","integrity":"sha512-ul0uz6ZnJOH6/kc0iTOUZKhu9LXGlxitlHMfMRstYFeKgxNLM5OvmCiu+D3F7bGRJqiu2lUlPDHsGQnL/Uj2bw==","tarball":format!("http://mock.reg/{name}/-/{filename}")},
    });
    if npm {
        version["_npmVersion"] = json!("1.0.0-test");
    }
    assert_eq!(
        doc,
        json!({
            "name":name,"_id":name,"description":"test libnpmpublish package","dist-tags":{"latest":"1.0.0"},
            "versions":{"1.0.0":version},"access":(access!="default").then_some(access),
            "_attachments":{(filename):{"content_type":"application/octet-stream","data":STANDARD.encode(data),"length":data.len()}}
        })
    );
}
#[test]
fn basic_publish() {
    metadata("libnpmpublish-test", "default", false, false);
}
#[test]
fn strip_patches() {
    metadata("libnpmpublish-test", "default", false, true);
}
#[test]
fn scoped() {
    metadata("@npmcli/libnpmpublish-test", "default", true, false);
}
#[test]
fn restricted() {
    metadata("@npmcli/libnpmpublish-test", "restricted", true, false);
}
#[test]
fn public_access() {
    metadata("libnpmpublish", "public", true, false);
}

fn rejects(field: &str, value: Value, code: &str) {
    let mut doc = json!({"name":"fixture","version":"1.0.0"});
    doc[field] = value;
    let error = settings(Path::new("."), &doc, &Options::default()).unwrap_err();
    assert_eq!(error.split(':').next(), Some(code));
}
#[test]
fn extensions() {
    rejects("packageExtensions", json!({"foo":{}}), "EPACKAGEEXTENSIONS");
}
#[test]
fn private() {
    rejects("private", json!(true), "EPRIVATE");
}
#[test]
fn unscoped() {
    rejects("publishConfig", json!({"access":"restricted"}), "EUNSCOPED");
}
#[test]
fn bad_version() {
    rejects("version", json!("not-semver"), "EBADSEMVER");
}

#[test]
fn legacy_metadata_keeps_registry_transport() {
    let doc = json!({"dist":{"tarball":"http://mock.reg/team/pkg/-/pkg-1.0.0.tgz"}});
    let target = super::unpublish::tarball("https://mock.reg/team/", "pkg", "1.0.0", &doc).unwrap();
    assert_eq!(target.as_str(), "https://mock.reg/team/pkg/-/pkg-1.0.0.tgz");
    assert!(super::unpublish::tarball("https://another.reg/team/", "pkg", "1.0.0", &doc).is_err());
}
