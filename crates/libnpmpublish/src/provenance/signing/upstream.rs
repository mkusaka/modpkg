//! npm/cli workspaces/libnpmpublish/test/publish.js:414,1019.
//! The signing service fixture lives only in this test module. Documents
//! assembled here stay in memory and never enter the registry transport.
use super::super::{Build, Engine, STANDARD, Value, statement};
use crate::{Options, metadata_document, provenance::attach, read_tarball};
use serde_json::json;
use std::path::Path;

const NAME: &str = "@npmcli/libnpmpublish-test";
const MEDIA: &str = "application/vnd.dev.sigstore.bundle.v0.3+json";

fn fixture(build: Build, env: &[(&str, &str)], provider: &str) -> Value {
    let mut archive = read_tarball(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/npmcli-libnpmpublish-test-1.0.0.tgz"),
    )
    .unwrap();
    archive.manifest = json!({
        "name":NAME, "version":"1.0.0","description":"test libnpmpublish package"
    });
    let options = Options {
        node_version: Some("24.24.0".into()),
        npm_version: Some("1.0.0-test".into()),
        ..Default::default()
    };
    let base = url::Url::parse("https://mock.reg/").unwrap();
    let metadata = metadata_document(&base, &archive, &options, "latest", "public").unwrap();
    let payload = statement(&archive, build, |key| {
        env.iter()
            .find_map(|(name, value)| (*name == key).then(|| (*value).to_owned()))
    })
    .unwrap();
    #[cfg(feature = "sigstore-tuf")]
    let _: sigstore_sign::types::Statement = serde_json::from_slice(&payload).unwrap();
    let bundle = json!({
        "mediaType":MEDIA,
        "dsseEnvelope":{"payloadType":"application/vnd.in-toto+json","payload":STANDARD.encode(payload)},
        "verificationMaterial":{"tlogEntries":[{"logIndex":"2513258"}]}
    });
    let doc = attach(metadata, &bundle, "latest").unwrap();
    let (log_url, messages) = build.notices(2513258);
    let (base, target) = {
        use std::collections::BTreeMap;
        let root = tempfile::tempdir().unwrap();
        let settings = BTreeMap::from([("registry".to_owned(), base.to_string())]);
        let cfg = modpkg_config::Config::load_from(root.path(), &BTreeMap::new(), &settings, None)
            .unwrap();
        crate::destination(base.as_str(), &cfg, &archive.manifest, &options).unwrap()
    };
    let mut posted = None;
    let url = crate::finish_upload(
        &mut archive,
        &target,
        false,
        &serde_json::to_vec(&doc).unwrap(),
        Some(log_url),
        |url, body, stage| {
            assert!(!stage);
            assert_eq!(url.as_str(), format!("{base}@npmcli%2flibnpmpublish-test"));
            posted = Some(serde_json::from_slice::<Value>(body).unwrap());
            Ok(b"{}".to_vec())
        },
    )
    .unwrap()
    .unwrap();
    let doc = posted.unwrap();
    let encoded = bundle.to_string();
    let version = json!({
        "_id":"@npmcli/libnpmpublish-test@1.0.0",
        "_nodeVersion":"24.24.0","_npmVersion":"1.0.0-test",
        "name":NAME,"version":"1.0.0","description":"test libnpmpublish package",
        "dist":{
            "shasum":"76b0bde442de8b240e3daec08cc6e6bcb7033875",
            "integrity":"sha512-ul0uz6ZnJOH6/kc0iTOUZKhu9LXGlxitlHMfMRstYFeKgxNLM5OvmCiu+D3F7bGRJqiu2lUlPDHsGQnL/Uj2bw==",
            "tarball":"http://mock.reg/@npmcli/libnpmpublish-test/-/@npmcli/libnpmpublish-test-1.0.0.tgz"
        }
    });
    assert_eq!(
        doc,
        json!({
            "_id":NAME,"name":NAME,"description":"test libnpmpublish package",
            "dist-tags":{"latest":"1.0.0"},"versions":{"1.0.0":version},"access":"public",
            "_attachments":{
                "@npmcli/libnpmpublish-test-1.0.0.tgz":{
                    "content_type":"application/octet-stream","length":archive.data.len(),"data":STANDARD.encode(&archive.data)
                },
                "@npmcli/libnpmpublish-test-1.0.0.sigstore":{
                    "content_type":MEDIA,"length":encoded.len(),"data":encoded
                }
            }
        })
    );
    let attachment = &doc["_attachments"]["@npmcli/libnpmpublish-test-1.0.0.sigstore"];
    let decoded: Value = serde_json::from_str(attachment["data"].as_str().unwrap()).unwrap();
    let statement: Value = serde_json::from_slice(
        &STANDARD
            .decode(decoded["dsseEnvelope"]["payload"].as_str().unwrap())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        statement["subject"],
        json!([{
            "name":"pkg:npm/%40npmcli/libnpmpublish-test@1.0.0",
            "digest":{"sha512":"ba5d2ecfa66724e1fafe473489339464a86ef4b5c69718ad94731f311b2d60578a83134b3393af9828aef83dc5edb19126a8aeda55253c31ec1909cbfd48f66f"}
        }])
    );
    assert_eq!(url, "https://search.sigstore.dev/?logIndex=2513258");
    assert_eq!(
        messages,
        [
            format!(
                "Signed provenance statement with source and build information from {provider}"
            ),
            format!("Provenance statement published to transparency log: {url}"),
        ]
    );
    statement["predicate"].clone()
}

#[test]
fn github_provenance_attachment() {
    let env = [
        (
            "GITHUB_WORKFLOW_REF",
            "github/foo/.github/workflows/publish.yml@refs/tags/pkg@1.0.0",
        ),
        ("GITHUB_REPOSITORY", "github/foo"),
        ("GITHUB_SERVER_URL", "https://github.com"),
        ("GITHUB_REF", "refs/tags/pkg@1.0.0"),
        ("GITHUB_SHA", "deadbeef"),
        ("GITHUB_RUN_ID", "123456"),
        ("GITHUB_RUN_ATTEMPT", "1"),
        ("RUNNER_ENVIRONMENT", "github-hosted"),
    ];
    let predicate = fixture(Build::Github, &env, "GitHub Actions");
    assert_eq!(
        predicate["buildDefinition"]["buildType"],
        "https://slsa-framework.github.io/github-actions-buildtypes/workflow/v1"
    );
    assert_eq!(
        predicate["buildDefinition"]["externalParameters"]["workflow"],
        json!({
            "ref":"refs/tags/pkg@1.0.0","repository":"https://github.com/github/foo","path":".github/workflows/publish.yml"
        })
    );
    assert_eq!(
        predicate["runDetails"]["builder"]["id"],
        "https://github.com/actions/runner/github-hosted"
    );
}

#[test]
fn gitlab_provenance_attachment() {
    let env = [
        ("CI", "true"),
        ("GITLAB_CI", "true"),
        ("CI_RUNNER_ID", "1"),
        ("CI_PROJECT_URL", "https://gitlab.com/gitlab/foo"),
        ("CI_COMMIT_SHA", "deadbeef"),
        ("CI_JOB_NAME", "job"),
    ];
    let predicate = fixture(Build::Gitlab, &env, "GitLab CI");
    assert_eq!(
        predicate["buildType"],
        "https://github.com/npm/cli/gitlab/v0alpha1"
    );
    assert_eq!(
        predicate["builder"]["id"],
        "https://gitlab.com/gitlab/foo/-/runners/1"
    );
    assert_eq!(
        predicate["invocation"]["configSource"],
        json!({
            "uri":"git+https://gitlab.com/gitlab/foo","digest":{"sha1":"deadbeef"},"entryPoint":"job"
        })
    );
}
