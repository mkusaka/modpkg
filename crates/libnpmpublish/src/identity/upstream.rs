//! npm/cli/test/lib/commands/publish.js. Exercise CI policy, archive and
//! metadata assembly in memory. These tests never invoke a signing service,
//! fetch TUF metadata, or send an unverified document to a registry.
use super::{Config, PackageIdentity, exchange_options};
use crate::{Archive, Options, PackOptions, Package, metadata_document, provenance};
use base64::{Engine, engine::general_purpose::STANDARD};
use modpkg_config::{
    Source,
    oidc::{
        ci::{Ci, Failure, Transport},
        publish::{PublishSource, VisibilityError},
    },
};
use serde_json::{Value, json};
use std::{cell::RefCell, path::Path};
use url::Url;

const REGISTRY: &str = "https://registry.npmjs.org/";
const KEY: &str = "//registry.npmjs.org/:_authToken";
const PKG: &str = "@npmcli/test-package";
const GITHUB: &str = "fixture.eyJyZXBvc2l0b3J5X3Zpc2liaWxpdHkiOiJwdWJsaWMifQ.fixture";
const GITLAB: &str = "fixture.eyJwcm9qZWN0X3Zpc2liaWxpdHkiOiJwdWJsaWMifQ.fixture";

struct Synthetic<'a> {
    token: &'a str,
    calls: &'a RefCell<Vec<String>>,
}

impl Transport for Synthetic<'_> {
    fn github(&self, url: &Url, authorization: &str) -> Option<Value> {
        assert_eq!(
            url.as_str(),
            "https://issuer.invalid/id?audience=npm%3Aregistry.npmjs.org"
        );
        assert_eq!(authorization, "fixture-request");
        self.calls.borrow_mut().push("identity".into());
        Some(json!({"value":self.token}))
    }

    fn exchange(&self, url: &Url, identity: &str) -> Result<Value, Failure> {
        assert_eq!(identity, self.token);
        let name = url
            .as_str()
            .strip_prefix("https://registry.npmjs.org/-/npm/v1/oidc/token/exchange/package/")
            .unwrap();
        self.calls.borrow_mut().push(format!("exchange:{name}"));
        Ok(json!({"token":"fixture-exchange"}))
    }

    fn visibility(&self, url: &Url, package: &str) -> Result<bool, VisibilityError> {
        assert_eq!(url.as_str(), REGISTRY);
        self.calls
            .borrow_mut()
            .push(format!("visibility:{package}"));
        Ok(true)
    }

    fn log(&self, _: &str, _: &str) {}
}

fn source(gitlab: bool, calls: &RefCell<Vec<String>>) -> impl PublishSource + '_ {
    Ci::detect(
        |key| {
            match key {
                "GITHUB_ACTIONS" if !gitlab => Some("true"),
                "GITLAB_CI" if gitlab => Some("true"),
                "NPM_ID_TOKEN" if gitlab => Some(GITLAB),
                "SIGSTORE_ID_TOKEN" if gitlab => Some("sigstore-only"),
                "ACTIONS_ID_TOKEN_REQUEST_URL" if !gitlab => Some("https://issuer.invalid/id"),
                "ACTIONS_ID_TOKEN_REQUEST_TOKEN" if !gitlab => Some("fixture-request"),
                _ => None,
            }
            .map(str::to_owned)
        },
        Synthetic {
            token: if gitlab { GITLAB } else { GITHUB },
            calls,
        },
    )
    .unwrap()
}

fn config(root: &Path, explicit: bool) -> Config {
    let user = root.join("user.npmrc");
    std::fs::write(&user, format!("{KEY}=existing-fallback\n")).unwrap();
    let mut cli = std::collections::BTreeMap::from([
        ("registry".into(), REGISTRY.to_owned()),
        ("userconfig".into(), user.display().to_string()),
    ]);
    if explicit {
        cli.insert("provenance".into(), "true".into());
    }
    Config::load_from(root, &Default::default(), &cli, None).unwrap()
}

fn infer(
    source: &impl PublishSource,
    config: &Config,
    name: &str,
    has_file: bool,
) -> (Config, bool) {
    let publisher = source.publisher(REGISTRY, name, config).unwrap();
    let (active, inferred) = exchange_options(
        REGISTRY,
        config,
        has_file,
        PackageIdentity {
            name,
            identity: source.identity(),
            sigstore_available: source.sigstore_available(),
            publisher: publisher.as_ref(),
        },
    );
    assert_eq!(active.get(KEY), Some("fixture-exchange"));
    assert_eq!(config.get(KEY), Some("existing-fallback"));
    let enabled = inferred || active.get("provenance") == Some("true");
    (active, enabled)
}

fn archive(root: &Path, manifest: &Value) -> Archive {
    let folder = root.join("package");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("package.json"), manifest.to_string()).unwrap();
    let package = Package::load(&folder).unwrap();
    let options = PackOptions {
        destination: folder.clone(),
        workspace_prefix: None,
        global_ignore_file: None,
        dry_run: true,
        ignore_scripts: true,
        foreground: false,
    };
    package.archive(&options, &[folder]).unwrap()
}

fn auto(gitlab: bool, explicit: bool) {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), explicit);
    let calls = RefCell::default();
    let publisher = source(gitlab, &calls);
    let (active, inferred) = infer(&publisher, &config, PKG, false);
    assert!(inferred);
    let expected = match (gitlab, explicit) {
        (true, _) => vec![
            "exchange:@npmcli%2ftest-package",
            "visibility:@npmcli/test-package",
        ],
        (false, true) => vec!["identity", "exchange:@npmcli%2ftest-package"],
        (false, false) => vec![
            "identity",
            "exchange:@npmcli%2ftest-package",
            "visibility:@npmcli/test-package",
        ],
    };
    assert_eq!(*calls.borrow(), expected);
    assert_eq!(config.source("provenance") == Some(Source::Cli), explicit);
    let archive = archive(dir.path(), &json!({"name":PKG,"version":"1.0.0"}));
    let build = if gitlab {
        provenance::Build::Gitlab
    } else {
        provenance::Build::Github
    };
    let statement = provenance::statement(&archive, build, |key| {
        match key {
            "GITHUB_REPOSITORY" => Some("github/foo"),
            "GITHUB_WORKFLOW_REF" => {
                Some("github/foo/.github/workflows/publish.yml@refs/tags/pkg@1.0.0")
            }
            "GITHUB_SERVER_URL" => Some("https://github.com"),
            "GITHUB_REF" => Some("refs/tags/pkg@1.0.0"),
            "GITHUB_SHA" | "CI_COMMIT_SHA" => Some("deadbeef"),
            "GITHUB_RUN_ID" => Some("123456"),
            "GITHUB_RUN_ATTEMPT" | "CI_RUNNER_ID" => Some("1"),
            "RUNNER_ENVIRONMENT" => Some("github-hosted"),
            "CI_PROJECT_URL" => Some("https://gitlab.com/gitlab/foo"),
            "CI_JOB_NAME" => Some("job"),
            _ => None,
        }
        .map(str::to_owned)
    })
    .unwrap();
    let body: Value = serde_json::from_slice(&statement).unwrap();
    assert_eq!(
        body["subject"][0]["name"],
        "pkg:npm/%40npmcli/test-package@1.0.0"
    );
    provenance::check_subject(&body["subject"][0], &archive.contents).unwrap();
    let bundle = json!({"mediaType":"application/vnd.dev.sigstore.bundle.v0.3+json","dsseEnvelope":{"payload":STANDARD.encode(statement)}});
    assert_attachment(&active, archive, &bundle);
}

fn assert_attachment(active: &Config, mut archive: Archive, bundle: &Value) {
    let doc = metadata_document(
        &Url::parse(REGISTRY).unwrap(),
        &archive,
        &Options::default(),
        "latest",
        "public",
    )
    .unwrap();
    let doc = provenance::attach(doc, bundle, "latest").unwrap();
    let target = Url::parse("https://registry.npmjs.org/@npmcli%2ftest-package").unwrap();
    let mut posted = None;
    crate::finish_upload(
        &mut archive,
        &target,
        false,
        &serde_json::to_vec(&doc).unwrap(),
        None,
        |url, payload, stage| {
            assert!(!stage);
            let auth = modpkg_npm_registry_fetch::get_auth(url.as_str(), active)
                .unwrap()
                .unwrap();
            assert!(auth == format!("Bearer {}", active.get(KEY).unwrap()).as_str());
            posted = Some(serde_json::from_slice::<Value>(payload).unwrap());
            Ok(b"{}".to_vec())
        },
    )
    .unwrap();
    let doc = posted.unwrap();
    let data = doc["_attachments"]["@npmcli/test-package-1.0.0.sigstore"]["data"]
        .as_str()
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(data).unwrap(), *bundle);
    assert_eq!(
        doc["versions"]["1.0.0"]["_id"],
        "@npmcli/test-package@1.0.0"
    );
}

// Line 1570.
#[test]
fn github_exchange_infers_signing() {
    auto(false, false)
}

// Line 1592.
#[test]
fn gitlab_exchange_infers_signing() {
    auto(true, false)
}

// Line 1631.
#[test]
fn explicit_signing_skips_inference() {
    auto(false, true)
}

// Line 1699. npm mocks verification here. Compare only the local document,
// using a generated statement bound to the archive packed above.
fn supplied(in_manifest: bool) {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), false);
    let file = dir.path().join("bundle.json");
    let mut manifest = json!({"name":PKG,"version":"1.0.0"});
    if in_manifest {
        manifest["publishConfig"] = json!({"provenance-file":file});
    }
    let options = Options {
        provenance_file: if in_manifest {
            None
        } else {
            Some(file.clone())
        },
        ..Default::default()
    };
    let selected =
        provenance::selected_file(dir.path(), options.provenance_file.as_deref(), &manifest)
            .unwrap();
    assert_eq!(selected, Some(file.as_path()));
    let calls = RefCell::default();
    let publisher = source(false, &calls);
    let (active, inferred) = infer(&publisher, &config, PKG, selected.is_some());
    assert!(!inferred);
    assert_eq!(
        *calls.borrow(),
        ["identity", "exchange:@npmcli%2ftest-package"]
    );
    let archive = archive(dir.path(), &manifest);
    let digest = STANDARD
        .decode(
            archive.contents["integrity"]
                .as_str()
                .unwrap()
                .strip_prefix("sha512-")
                .unwrap(),
        )
        .unwrap()
        .iter()
        .fold(String::new(), |mut hex, byte| {
            use std::fmt::Write;
            write!(&mut hex, "{byte:02x}").unwrap();
            hex
        });
    let payload = json!({
        "_type":"https://in-toto.io/Statement/v0.1",
        "subject":[{"name":"pkg:npm/%40npmcli/test-package@1.0.0",
            "digest":{"sha512":digest}}],
        "predicateType":"https://slsa.dev/provenance/v0.2","predicate":{}
    });
    let bundle = json!({
        "mediaType":"application/vnd.dev.sigstore.bundle+json;version=0.2",
        "verificationMaterial":{"x509CertificateChain":{"certificates":[{"rawBytes":"dGVzdA=="}]},"tlogEntries":[]},
        "dsseEnvelope":{"payload":STANDARD.encode(payload.to_string()),"payloadType":"application/vnd.in-toto+json",
            "signatures":[{"keyid":"","sig":"dGVzdA=="}]}
    });
    std::fs::write(&file, serde_json::to_vec_pretty(&bundle).unwrap()).unwrap();
    let (loaded, subject) = provenance::read_bundle(selected.unwrap()).unwrap();
    provenance::check_subject(&subject, &archive.contents).unwrap();
    assert_eq!(loaded, bundle);
    assert_attachment(&active, archive, &loaded);
}

#[test]
fn cli_file_precedes_inference() {
    supplied(false)
}

#[test]
fn manifest_file_precedes_inference() {
    supplied(true)
}

// Line 1824.
#[test]
fn workspace_inference_does_not_leak_to_file_member() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), false);
    let source_before = config.source("provenance");
    assert!(matches!(source_before, None | Some(Source::Default)));
    let calls = RefCell::default();
    let publisher = source(false, &calls);
    let inputs = [
        ("workspace-auto-provenance", None),
        (
            "workspace-file-provenance",
            Some(dir.path().join("provenance.json")),
        ),
    ];
    let observed = inputs
        .iter()
        .map(|(name, file)| {
            let (_, auto) = infer(&publisher, &config, name, file.is_some());
            (*name, auto, file.as_deref())
        })
        .collect::<Vec<_>>();
    assert_eq!(
        observed,
        [
            ("workspace-auto-provenance", true, None),
            ("workspace-file-provenance", false, inputs[1].1.as_deref()),
        ]
    );
    assert_eq!(
        *calls.borrow(),
        [
            "identity",
            "exchange:workspace-auto-provenance",
            "visibility:workspace-auto-provenance",
            "identity",
            "exchange:workspace-file-provenance"
        ]
    );
    assert_eq!(config.source("provenance"), source_before);
}

#[test]
fn manifest_cannot_read_provenance_outside_the_package() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = json!({"publishConfig":{"provenance-file":"../outside.json"}});
    assert!(provenance::selected_file(dir.path(), None, &manifest).is_err());
    let explicit = Path::new("approved.json");
    assert_eq!(
        provenance::selected_file(dir.path(), Some(explicit), &manifest).unwrap(),
        Some(explicit)
    );
    let manifest = json!({"publishConfig":{"provenance-file":"bundle.json"}});
    assert_eq!(
        provenance::selected_file(dir.path(), None, &manifest).unwrap(),
        Some(Path::new("bundle.json"))
    );
}
