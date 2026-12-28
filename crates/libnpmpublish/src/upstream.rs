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

#[path = "../../cli/tests/support/registry.rs"]
mod registry;

#[test]
fn other_error_code() {
    use modpkg_npm_registry_fetch::errors::HttpError;
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let target = base.join("libnpmpublish").unwrap();
    let root = tempfile::tempdir().unwrap();
    let cfg = Config::load_from(
        root.path(),
        &Default::default(),
        &[
            ("registry".into(), base.to_string()),
            (
                "userconfig".into(),
                root.path().join("npmrc").display().to_string(),
            ),
        ]
        .into(),
        None,
    )
    .unwrap();
    let data = include_bytes!("../tests/npmcli-libnpmpublish-test-1.0.0.tgz");
    let name = "libnpmpublish";
    let archive = Archive {
        manifest: json!({"name":name,"version":"1.0.0","description":"some stuff"}),
        data: data.to_vec(),
        contents: json!({"shasum":"76b0bde442de8b240e3daec08cc6e6bcb7033875","integrity":"sha512-ul0uz6ZnJOH6/kc0iTOUZKhu9LXGlxitlHMfMRstYFeKgxNLM5OvmCiu+D3F7bGRJqiu2lUlPDHsGQnL/Uj2bw=="}),
    };
    let opts = Options {
        npm_version: Some("1.0.0-test".into()),
        node_version: Some("24.24.0".into()),
        ..Default::default()
    };
    let body = build_metadata(&base, &archive, &opts, "latest", "default").unwrap();
    let server = registry::serve(
        listener,
        vec![("500 Internal Server Error", json!({"error":"go away"}))],
    );
    let err = upload_metadata(&target, &cfg, &body, false).unwrap_err();
    let calls = server.join().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "PUT /libnpmpublish");
    let tarball = format!("{base}libnpmpublish/-/libnpmpublish-1.0.0.tgz");
    assert_eq!(
        calls[0].1,
        json!({
            "name":name,"_id":name,"description":"some stuff","access":null,
            "dist-tags":{"latest":"1.0.0"},"versions":{"1.0.0":{
                "name":name,"version":"1.0.0","_id":"libnpmpublish@1.0.0","description":"some stuff",
                "_nodeVersion":"24.24.0","_npmVersion":"1.0.0-test","dist":{
                    "shasum":archive.contents["shasum"],"integrity":archive.contents["integrity"],
                    "tarball":tarball
                }
            }},
            "_attachments":{"libnpmpublish-1.0.0.tgz":{
                "content_type":"application/octet-stream","data":STANDARD.encode(data),"length":data.len()
            }}
        })
    );
    let http = err.get_ref().unwrap().downcast_ref::<HttpError>().unwrap();
    assert_eq!(http.code, "E500");
    assert!(http.message().contains("go away"));
    assert!(!err.to_string().contains("go away"));
}

#[test]
fn directory_metadata_uses_only_packed_authors_and_readme() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let readme = "# Example\n\nA packed\nsummary.\n\nDetails.\n";
    let authors = "  # Contributors\r\nTaylor <taylor@example.org> (https://example.org/)\r\n";
    let pack = |manifest: Value| {
        std::fs::write(root.join("package.json"), manifest.to_string()).unwrap();
        std::fs::write(root.join("README.md"), readme).unwrap();
        std::fs::write(root.join("AUTHORS"), authors).unwrap();
        let options = PackOptions {
            dry_run: true,
            destination: root.to_owned(),
            ignore_scripts: true,
            foreground: false,
            workspace_prefix: None,
            global_ignore_file: None,
        };
        let mut archive = Package::load(root).unwrap().archive(&options, &[]).unwrap();
        let bytes = archive.data.clone();
        std::fs::write(root.join("README.md"), "Edited after packing").unwrap();
        std::fs::remove_file(root.join("AUTHORS")).unwrap();
        prepare_directory_metadata(&mut archive).unwrap();
        assert_eq!(archive.data, bytes);
        metadata_document(
            &Url::parse("https://registry.example/").unwrap(),
            &archive,
            &Options::default(),
            "latest",
            "public",
        )
        .unwrap()
    };
    let doc = pack(json!({"name":"demo","version":"1.0.0"}));
    let version = &doc["versions"]["1.0.0"];
    assert_eq!(doc["description"], "A packed summary.");
    assert_eq!(version["description"], doc["description"]);
    assert_eq!(version["readme"], readme);
    assert_eq!(version["readmeFilename"], "README.md");
    assert_eq!(
        version["contributors"],
        json!([{"name":"Taylor","email":"taylor@example.org","url":"https://example.org/"}])
    );

    let explicit = pack(json!({
        "name":"demo","version":"1.0.0","description":"Explicit","readme":"Existing",
        "contributors":["Alex <alex@example.org>"]
    }));
    let version = &explicit["versions"]["1.0.0"];
    assert_eq!(explicit["description"], "Explicit");
    assert_eq!(version["readme"], "Existing");
    assert_eq!(
        version["contributors"],
        json!([{"name":"Alex","email":"alex@example.org"}])
    );
}
