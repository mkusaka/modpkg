//! npm/cli publish.js:1424,1479 and stage/index.js:35, with synthetic identities.
#![cfg(target_os = "linux")]

use modpkg_config::{
    Config,
    oidc::{
        Identity, Provider,
        publish::{Publisher, VisibilityError},
    },
};
use modpkg_libnpmpublish::{Options, PackageIdentity, publish_with_identity};
use std::{
    fs,
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Command, Stdio},
};

struct Fixture(Option<&'static str>);

impl Publisher for Fixture {
    fn request(&self, audience: &str) -> Option<String> {
        assert_eq!(audience, "npm:127.0.0.1");
        Some("fixture-id".into())
    }

    fn exchange(&self, identity: &str) -> std::io::Result<Option<String>> {
        assert_eq!(identity, "fixture-id");
        Ok(self.0.map(str::to_owned))
    }

    fn visibility(&self) -> Result<bool, VisibilityError> {
        panic!("no public visibility claims")
    }

    fn verbose(&self, _: &str) {}
}

fn exercise(case: &str) {
    let stage = case == "oidc-stage";
    let fallback = case == "oidc-fallback";
    let mut server = Command::new("python3")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["../../tools/identity-mtls.py", case])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
    let root = PathBuf::from(lines.next().unwrap().unwrap());
    let registry = lines.next().unwrap().unwrap();
    assert!(root.is_absolute() && registry.starts_with("https://127.0.0.1:"));
    let user = root.join("user.npmrc");
    let cli = [
        ("userconfig".into(), user.display().to_string()),
        ("registry".into(), registry.clone()),
    ];
    let config = Config::load_from(&root, &Default::default(), &cli.into(), None).unwrap();
    let key = format!("{}:_authToken", registry.strip_prefix("https:").unwrap());
    let opts = Options {
        ignore_scripts: true,
        stage,
        ..Default::default()
    };
    for (name, token) in [
        ("workflow-one", Some("first-exchange")),
        ("workflow-two", None),
        ("workflow-three", Some("third-exchange")),
    ] {
        let path = root.join(name);
        fs::create_dir(&path).unwrap();
        let manifest = serde_json::json!({"name":name,"version":"1.0.0"});
        fs::write(path.join("package.json"), manifest.to_string()).unwrap();
        let result = publish_with_identity(
            &path,
            &opts,
            &[],
            (&registry, &config),
            PackageIdentity {
                name,
                identity: Identity {
                    provider: Provider::Github {
                        request_permitted: true,
                    },
                    token: None,
                },
                sigstore_available: false,
                publisher: &Fixture(token),
            },
        );
        assert_eq!(config.get(&key), fallback.then_some("existing-fallback"));
        if token.is_none() && !fallback {
            assert!(result.err().unwrap().starts_with("ENEEDAUTH"));
        } else {
            assert_eq!(result.unwrap().contents["name"], name);
        }
        if stage {
            break;
        }
    }
    // EOF releases the server's temporary directory after the last upload.
    drop(server.stdin.take());
    assert!(server.wait().unwrap().success());
}

#[test]
fn exchange_failure_restores_configured_identity() {
    exercise("oidc-fallback");
}

#[test]
fn missing_fallback_stops_before_request_and_next_operation_recovers() {
    exercise("oidc-missing");
}

#[test]
fn stage_uses_exchanged_identity_for_both_requests() {
    exercise("oidc-stage");
}
