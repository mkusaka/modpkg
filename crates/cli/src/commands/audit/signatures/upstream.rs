//! Pinned npm/cli test/lib/commands/audit.js, signature verification cases.
//! All package data and registry responses come from the local fixture.
use super::{Config, TrustProvider, Value, audit_with_provider, json, registry};
use crate::commands::workspaces::Selection;
use std::{cell::Cell, collections::BTreeMap, fs, net::TcpListener, sync::Arc};

mod attestations;

type VerificationFactory =
    Box<dyn Fn(&Value, bool) -> Result<Arc<dyn super::SigstoreVerifier>, String>>;

struct Provider {
    verifier: Option<VerificationFactory>,
    expected: String,
    calls: Cell<usize>,
    target: Result<Option<Vec<u8>>, String>,
}

impl TrustProvider for Provider {
    fn attestations(
        &self,
        manifest: &Value,
        trusted_keys: bool,
    ) -> Result<Arc<dyn super::SigstoreVerifier>, String> {
        assert_eq!(trusted_keys, matches!(self.target, Ok(Some(_))));
        self.verifier.as_ref().unwrap()(manifest, trusted_keys)
    }

    fn target(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        assert_eq!(name, self.expected);
        self.calls.set(self.calls.get() + 1);
        self.target.clone()
    }
}

fn fixture() -> Value {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/audit.json"
    )))
    .unwrap()
}

#[derive(Default)]
struct Run {
    verifier: Option<VerificationFactory>,
    json: bool,
    include: bool,
    requests: Vec<String>,
    warnings: Vec<String>,
    registry: String,
}

impl Run {
    fn execute(
        &mut self,
        case: &str,
        target: Result<Option<Vec<u8>>, String>,
        replies: Vec<(&'static str, Value)>,
    ) -> Result<(i32, String), String> {
        self.project(&fixture()["fixtures"][case], target, replies)
    }

    fn project(
        &mut self,
        project: &Value,
        target: Result<Option<Vec<u8>>, String>,
        replies: Vec<(&'static str, Value)>,
    ) -> Result<(i32, String), String> {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for field in ["package.json", "package-lock.json"] {
            fs::write(root.join(field), project[field].to_string()).unwrap();
        }
        for (name, files) in project["node_modules"].as_object().unwrap() {
            let dir = root.join("node_modules").join(name);
            fs::create_dir_all(&dir).unwrap();
            let package = files["package.json"].to_string();
            fs::write(dir.join("package.json"), package).unwrap();
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = registry::serve(listener, replies);
        let provider = Provider {
            verifier: self.verifier.take(),
            expected: format!("{addr}/keys.json"),
            calls: Cell::new(0),
            target,
        };
        self.registry = format!("http://{addr}/");
        let env = BTreeMap::from([
            ("HOME".into(), root.display().to_string()),
            ("PREFIX".into(), root.display().to_string()),
        ]);
        let cli = BTreeMap::from([
            ("registry".into(), self.registry.clone()),
            ("cache".into(), root.join("cache").display().to_string()),
            ("fetch-retries".into(), "0".into()),
            ("fetch-timeout".into(), "2000".into()),
            ("color".into(), "false".into()),
            ("include-attestations".into(), self.include.to_string()),
        ]);
        let cfg = Config::load_from(root, &env, &cli, None).unwrap();
        let selection = Selection {
            workspace_prefix: Some(root.into()),
            args: vec!["signatures".into()],
            targets: vec![(None, root.into())],
        };
        let reply = audit_with_provider(
            &cfg,
            &selection,
            &selection.args,
            self.json,
            Some(&provider),
            |message| self.warnings.push(message.to_owned()),
        );
        self.requests = server.join().unwrap().into_iter().map(|r| r.0).collect();
        assert_eq!(provider.calls.get(), 1);
        reply
    }

    fn check_warning(&self) {
        let warning = format!(
            "Fetching verification keys using TUF failed.  Fetching directly from {}.",
            self.registry
        );
        assert_eq!(self.warnings, [warning]);
    }
}

fn assert_verified(output: (i32, String)) {
    let (code, report) = output;
    assert_eq!(code, 0);
    let (heading, details) = report.split_once('\n').unwrap();
    let seconds = heading
        .strip_prefix("audited 1 package in ")
        .unwrap()
        .strip_suffix('s')
        .unwrap();
    assert!(seconds.parse::<u64>().is_ok());
    let normalized = format!("audited 1 package in xxx\n{details}");
    assert_eq!(fixture()["cases"]["981"]["expected"], normalized);
}

// audit.js:1049
#[test]
fn with_key_fallback_to_legacy_api() {
    let fixture = fixture();
    let keys = json!({"keys":fixture["keys"]["981"]});
    let pack = fixture["packs"]["981-kms-demo"].clone();
    let mut run = Run::default();
    let replies = vec![("200 OK", keys), ("200 OK", pack)];
    assert_verified(run.execute("981", Ok(None), replies).unwrap());
    run.check_warning();
    assert_eq!(run.requests, ["GET /-/npm/v1/keys", "GET /kms-demo"]);
}

// audit.js:1765
#[test]
fn errors_when_tuf_errors() {
    let mut run = Run::default();
    let message = "error refreshing TUF metadata";
    let error = run
        .execute("1205", Err(message.into()), vec![])
        .unwrap_err();
    assert_eq!(error, message);
    assert!(run.warnings.is_empty());
    assert!(run.requests.is_empty());
}

// audit.js:1785
#[test]
fn errors_when_the_keys_endpoint_errors() {
    let mut run = Run::default();
    let replies = vec![("500 Internal Server Error", json!({"error":"keys broke"}))];
    let error = run.execute("1205", Ok(None), replies).unwrap_err();
    assert!(error.contains("keys broke"), "{error}");
    run.check_warning();
    assert_eq!(run.requests, ["GET /-/npm/v1/keys"]);
}

// audit.js:981
#[test]
fn trusted_target_has_priority_over_the_legacy_api() {
    let fixture = fixture();
    let pack = fixture["packs"]["981-kms-demo"].clone();
    let mut run = Run::default();
    let reply = Ok(Some(target_keys()));
    let replies = vec![("200 OK", pack)];
    assert_verified(run.execute("981", reply, replies).unwrap());
    assert!(run.warnings.is_empty());
    assert_eq!(run.requests, ["GET /kms-demo"]);
}

fn target_keys() -> Vec<u8> {
    let fixture = fixture();
    let key = &fixture["keys"]["981"][0];
    let target = json!({"keys":[{
        "keyId":key["keyid"],"keyUsage":"npm:signatures",
        "publicKey":{"keyDetails":"PKIX_ECDSA_P256_SHA_256","rawBytes":key["key"],
                     "validFor":{"start":"1999-01-01T00:00:00.000Z"}}
    }]});
    serde_json::to_vec(&target).unwrap()
}

#[cfg(feature = "sigstore-tuf")]
pub(super) fn signed_project(
    policy: super::verified::Policy,
    manifest: Value,
    body: Value,
) -> Result<Value, String> {
    let project = json!({
        "package.json": {"name":"consumer","dependencies":{"sigstore":"2.0.0"}},
        "node_modules":{"sigstore":{"package.json":{"name":"sigstore","version":"2.0.0"}}},
        "package-lock.json": {
            "lockfileVersion":3,
            "packages":{
                "":{"name":"consumer","dependencies":{"sigstore":"2.0.0"}},
                "node_modules/sigstore":{"version":"2.0.0"}
            }
        }
    });
    let pack = json!({"name":"sigstore","versions":{"2.0.0":manifest}});
    let mut run = Run {
        verifier: Some(Box::new(move |package, trusted| {
            assert!(!trusted);
            policy.attestations(package, trusted)
        })),
        json: true,
        include: true,
        ..Run::default()
    };
    let replies = vec![
        ("404 Not Found", json!({})),
        ("200 OK", pack),
        ("200 OK", body),
    ];
    let result = run.project(&project, Ok(None), replies);
    assert_eq!(
        run.requests,
        [
            "GET /-/npm/v1/keys",
            "GET /sigstore",
            "GET /-/npm/v1/attestations/sigstore@2.0.0"
        ]
    );
    run.check_warning();
    let (status, report) = result?;
    assert_eq!(status, 0, "{report}");
    Ok(serde_json::from_str(&report).unwrap())
}
