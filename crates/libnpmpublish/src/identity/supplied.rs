//! npm/cli test/lib/commands/publish.js:1699. Exercise the real preparation
//! path without creating a registry client or simulating a valid signature.
//! An explicit caller policy is required even for matching publishConfig.
use super::{Config, Identity, Options, PackageIdentity, Publisher, prepare};
use crate::provenance::Supplied;
use modpkg_config::oidc::{Provider, publish::VisibilityError};
use serde_json::json;
use sigstore_verify::trust_root::SIGSTORE_PRODUCTION_TRUSTED_ROOT;

struct Public;

impl Publisher for Public {
    fn request(&self, audience: &str) -> Option<String> {
        assert_eq!(audience, "npm:registry.invalid");
        Some("fixture.eyJyZXBvc2l0b3J5X3Zpc2liaWxpdHkiOiJwdWJsaWMifQ.fixture".into())
    }

    fn exchange(&self, _: &str) -> std::io::Result<Option<String>> {
        Ok(Some("fixture-exchange".into()))
    }

    fn visibility(&self) -> Result<bool, VisibilityError> {
        panic!("automatic provenance must not run with a supplied file")
    }

    fn verbose(&self, _: &str) {}
}

fn supplied(in_manifest: bool) {
    const REGISTRY: &str = "https://registry.invalid/";
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let path = root.join("bundle.json");
    std::fs::write(
        &path,
        include_str!("../../tests/fixtures/sigstore-js-2.0.0.json"),
    )
    .unwrap();
    let mut manifest = json!({"name":"sigstore","version":"2.0.0"});
    if in_manifest {
        manifest["publishConfig"] = json!({"provenance-file":path});
    }
    let package = root.join("package.json");
    std::fs::write(&package, manifest.to_string()).unwrap();
    let opts = Options {
        supplied_provenance: Some(Supplied::load(
            &path,
            SIGSTORE_PRODUCTION_TRUSTED_ROOT.as_bytes(),
            "https://github.com/sigstore/sigstore-js/.github/workflows/release.yml@refs/heads/main",
            "https://token.actions.githubusercontent.com",
        ).unwrap()),
        provenance_file: Some(path),
        ignore_scripts: true,
        ..Default::default()
    };
    let cli = [
        (
            "userconfig".into(),
            root.join("user.npmrc").display().to_string(),
        ),
        ("registry".into(), REGISTRY.into()),
    ];
    let config = Config::load_from(root, &Default::default(), &cli.into(), None).unwrap();
    let prepare_only = || {
        prepare(
            root,
            &opts,
            (REGISTRY, &config),
            PackageIdentity {
                name: "sigstore",
                identity: Identity {
                    provider: Provider::Github {
                        request_permitted: true,
                    },
                    token: None,
                },
                publisher: &Public,
                sigstore_available: false,
            },
        )
    };
    let (active, target) = prepare_only().unwrap();
    assert_eq!(target.as_str(), "https://registry.invalid/sigstore");
    let key = "//registry.invalid/:_authToken";
    assert_eq!(active.get(key), Some("fixture-exchange"));
    assert_eq!(config.get(key), None);
    if in_manifest {
        manifest["publishConfig"]["provenance-file"] = "another-bundle.json".into();
        std::fs::write(&package, manifest.to_string()).unwrap();
        assert!(
            matches!(prepare_only(), Err(error) if error.contains("unsupported publishConfig"))
        );
    }
}

#[test]
fn explicit_file_prevents_automatic_provenance() {
    supplied(false);
}

#[test]
fn matching_publish_config_file_prevents_automatic_provenance() {
    supplied(true);
}
