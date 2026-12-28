//! Pinned npm/cli test/lib/commands/publish.js cases. Identity issuers
//! and exchange endpoints are simulated, uploads use a loopback TLS origin.
use super::{execute_with_source, registry_for};
use modpkg_config::oidc::{
    ci::{Ci, Failure, Transport},
    publish::{PublishSource, VisibilityError},
};
use serde_json::{Value, json};
use std::cell::RefCell;
use url::Url;

const PRIVATE: &str = "fixture.eyJyZXBvc2l0b3J5X3Zpc2liaWxpdHkiOiJwcml2YXRlIn0.fixture";
const PUBLIC: &str = "fixture.eyJyZXBvc2l0b3J5X3Zpc2liaWxpdHkiOiJwdWJsaWMifQ.fixture";

struct Fixture<'a> {
    case: &'a str,
    registry: &'a str,
    events: &'a RefCell<Vec<&'static str>>,
    logs: &'a RefCell<Vec<String>>,
}

impl Fixture<'_> {
    fn token(&self) -> &'static str {
        match self.case {
            "private-package" | "fallback-public" | "explicit-false" => PUBLIC,
            "gitlab-public" => "fixture.eyJwcm9qZWN0X3Zpc2liaWxpdHkiOiJwdWJsaWMifQ.fixture",
            "circle" => "fixture.circle",
            _ => PRIVATE,
        }
    }
}

impl Transport for Fixture<'_> {
    fn check_issuer(&self, url: &Url) -> Result<(), Failure> {
        if matches!(
            self.case,
            "fallback-unknown" | "dry-run" | "dry-run-implicit"
        ) {
            assert_eq!(
                url.as_str(),
                "https://issuer.invalid/id?audience=npm%3A127.0.0.1"
            );
            self.events.borrow_mut().push("validate");
        }
        if self.case == "fallback-unknown" {
            return Err(Failure::Unknown);
        }
        Ok(())
    }

    fn github(&self, url: &Url, authorization: &str) -> Option<Value> {
        assert_eq!(
            url.as_str(),
            "https://issuer.invalid/id?audience=npm%3A127.0.0.1"
        );
        assert_eq!(authorization, "fixture-request");
        self.events.borrow_mut().push("issuer");
        match self.case {
            "fallback-status" => None,
            "fallback-value" => Some(json!({"value":null})),
            _ => Some(json!({"value":self.token()})),
        }
    }

    fn exchange(&self, url: &Url, identity: &str) -> Result<Value, Failure> {
        if self.case == "sequence" {
            let index = self.events.borrow().len() / 2;
            let package = ["workflow-one", "workflow-two", "workflow-three"][index];
            let route = "-/npm/v1/oidc/token/exchange/package/";
            assert_eq!(url.as_str(), format!("{}{route}{package}", self.registry));
            assert_eq!(identity, PRIVATE);
            self.events.borrow_mut().push("exchange");
            return match index {
                0 => Ok(json!({"token":"first-exchange"})),
                1 => Err(Failure::Unknown),
                _ => Ok(json!({"token":"third-exchange"})),
            };
        }
        let route = "-/npm/v1/oidc/token/exchange/package/@npmcli%2ftest-package";
        assert_eq!(url.as_str(), format!("{}{route}", self.registry));
        assert_eq!(identity, self.token());
        self.events.borrow_mut().push("exchange");
        match self.case {
            "fallback-reject" | "fallback-public" => Err(Failure::Rejected),
            "fallback-no-message" => Err(Failure::Unknown),
            "fallback-invalid" => Ok(json!({"token":null})),
            _ => Ok(json!({"token":"fixture-exchange"})),
        }
    }

    fn visibility(&self, registry: &Url, package: &str) -> Result<bool, VisibilityError> {
        assert_eq!(self.case, "private-package");
        assert_eq!(registry.as_str(), self.registry);
        assert_eq!(package, "@npmcli/test-package");
        self.events.borrow_mut().push("visibility");
        Ok(false)
    }

    fn log(&self, level: &str, message: &str) {
        self.logs
            .borrow_mut()
            .push(format!("{level} oidc {message}"));
    }
}

fn exercise(test: &str, case: &str, warning: Option<&str>) {
    let Some(registry) = registry_for(&format!("provider::{test}"), case) else {
        return;
    };
    let port = registry
        .strip_prefix("https://127.0.0.1:")
        .and_then(|url| url.strip_suffix('/'))
        .unwrap()
        .parse::<u16>()
        .unwrap();
    assert_eq!(registry, format!("https://127.0.0.1:{port}/"));
    let events = RefCell::default();
    let logs = RefCell::default();
    let transport = Fixture {
        case,
        registry: &registry,
        events: &events,
        logs: &logs,
    };
    let identity = transport.token();
    let provider = match case {
        "fallback-local" => "",
        "fallback-gitlab" | "gitlab" | "gitlab-public" => "GITLAB_CI",
        "fallback-circle" | "circle" => "CIRCLECI",
        _ => "GITHUB_ACTIONS",
    };
    let env = |key: &str| {
        match key {
            key if key == provider => Some("true"),
            "NPM_ID_TOKEN" if matches!(case, "gitlab" | "gitlab-public" | "circle") => {
                Some(identity)
            }
            "ACTIONS_ID_TOKEN_REQUEST_URL" if matches!(case, "fallback-url" | "dry-run-url") => {
                Some("//github.com")
            }
            "ACTIONS_ID_TOKEN_REQUEST_URL" if case != "fallback-github" => {
                Some("https://issuer.invalid/id")
            }
            "ACTIONS_ID_TOKEN_REQUEST_TOKEN" => Some("fixture-request"),
            _ => None,
        }
        .map(str::to_owned)
    };
    let source = Ci::detect(env, transport);
    let mut args = vec![
        "--ignore-scripts".into(),
        "--registry".into(),
        registry.clone(),
    ];
    if case.starts_with("dry-run") {
        args.push("--dry-run".into());
    }
    if case == "dry-run" {
        args.push("--offline".into());
    }
    if case == "dry-run-implicit" {
        args = vec!["--ignore-scripts".into(), "--dry-run".into()];
    }
    if case == "explicit-false" {
        args.push("--no-provenance".into());
    }
    let source = source.as_ref().map(|ci| ci as &dyn PublishSource);
    if case == "sequence" {
        for member in ["workflow-one", "workflow-two", "workflow-three"] {
            args.push(format!("./{member}"));
            let result = execute_with_source(&args, false, false, source);
            args.pop();
            if member == "workflow-two" {
                assert!(result.unwrap_err().starts_with("ENEEDAUTH"));
            } else {
                result.unwrap();
            }
        }
    } else {
        execute_with_source(&args, false, case == "stage", source).unwrap();
    }
    let expected: &[&str] = match case {
        "dry-run" | "dry-run-implicit" | "fallback-unknown" => &["validate"],
        "dry-run-url" | "fallback-local" | "fallback-github" | "fallback-gitlab"
        | "fallback-circle" | "fallback-url" => &[],
        "fallback-status" | "fallback-value" => &["issuer"],
        "circle" | "gitlab" | "gitlab-public" => &["exchange"],
        "private-package" => &["issuer", "exchange", "visibility"],
        "sequence" => &[
            "issuer", "exchange", "issuer", "exchange", "issuer", "exchange",
        ],
        _ => &["issuer", "exchange"],
    };
    assert_eq!(events.borrow().as_slice(), expected);
    if let Some(message) = warning {
        assert!(
            logs.borrow().iter().any(|entry| entry == message),
            "{logs:?}"
        );
    }
}

// Line 1098.
#[test]
fn issuer_status_falls_back() {
    exercise(
        "issuer_status_falls_back",
        "fallback-status",
        Some("verbose oidc Failed to fetch id_token from GitHub: received an invalid response"),
    );
}

// Line 1115.
#[test]
fn issuer_empty_value_falls_back() {
    exercise(
        "issuer_empty_value_falls_back",
        "fallback-value",
        Some("verbose oidc Failed to fetch id_token from GitHub: missing value"),
    );
}

// Line 1132.
#[test]
fn exchange_rejection_falls_back() {
    exercise(
        "exchange_rejection_falls_back",
        "fallback-reject",
        Some(
            "verbose oidc Failed token exchange request with body message: oidc token exchange failed",
        ),
    );
}

// Line 1156.
#[test]
fn exchange_missing_message_falls_back() {
    exercise(
        "exchange_missing_message_falls_back",
        "fallback-no-message",
        Some("verbose oidc Failed token exchange request with body message: Unknown error"),
    );
}

// Line 1178.
#[test]
fn exchange_missing_token_falls_back() {
    exercise(
        "exchange_missing_token_falls_back",
        "fallback-invalid",
        Some(
            "verbose oidc Failed because token exchange was missing the token in the response body",
        ),
    );
}

// Line 1201.
#[test]
fn github_missing_request_url() {
    exercise(
        "github_missing_request_url",
        "fallback-github",
        Some(
            "silly oidc Skipped because incorrect permissions for id-token within GitHub workflow",
        ),
    );
}

// Line 1214.
#[test]
fn gitlab_missing_identity() {
    exercise(
        "gitlab_missing_identity",
        "fallback-gitlab",
        Some("silly oidc Skipped because no id_token available"),
    );
}

// Line 1227.
#[test]
fn no_ci_provider() {
    exercise("no_ci_provider", "fallback-local", None);
}

// Line 1239.
#[test]
fn github_default_registry_route() {
    exercise("github_default_registry_route", "github", None);
}

// Line 1259.
#[test]
fn malformed_provider_url() {
    exercise(
        "malformed_provider_url",
        "fallback-url",
        Some("verbose oidc Failure with message: Invalid URL"),
    );
}

// Line 1308.
#[test]
fn gitlab_default_registry_route() {
    exercise("gitlab_default_registry_route", "gitlab", None);
}

// Line 1324.
#[test]
fn circle_missing_identity() {
    exercise(
        "circle_missing_identity",
        "fallback-circle",
        Some("silly oidc Skipped because no id_token available"),
    );
}

// Line 1337.
#[test]
fn circle_default_registry_route() {
    exercise("circle_default_registry_route", "circle", None);
}

// Line 1355.
#[test]
fn github_custom_registry() {
    exercise("github_custom_registry", "custom-config", None);
}

// Line 1375.
#[test]
fn github_custom_scope_mapping() {
    exercise("github_custom_scope_mapping", "custom-scope", None);
}

// Line 1398.
#[test]
fn github_publish_config_route() {
    exercise("github_publish_config_route", "custom-manifest", None);
}

// Line 1610.
#[test]
fn gitlab_without_sigstore() {
    exercise("gitlab_without_sigstore", "gitlab-public", None);
}

// Line 1653.
#[test]
fn explicit_false_prevents_inference() {
    exercise("explicit_false_prevents_inference", "explicit-false", None);
}

// Line 1955.
#[test]
fn rejected_exchange_does_not_attest() {
    exercise(
        "rejected_exchange_does_not_attest",
        "fallback-public",
        Some(
            "verbose oidc Failed token exchange request with body message: oidc token exchange failed",
        ),
    );
}

// Line 1980.
#[test]
fn private_package_does_not_attest() {
    exercise("private_package_does_not_attest", "private-package", None);
}

// Line 2003.
#[test]
fn private_repository_skips_visibility() {
    exercise("private_repository_skips_visibility", "private-repo", None);
}

// publish.js:1479. Three operations reuse the same detected CI source.
#[test]
fn sequential_exchange_failure_then_recovery() {
    exercise(
        "sequential_exchange_failure_then_recovery",
        "sequence",
        None,
    );
}

// stage/index.js:35. Verify both the version GET and the stage POST.
#[test]
fn stage_with_exchanged_identity() {
    exercise("stage_with_exchanged_identity", "stage", None);
}

// publish.js:1540. The transport checks the issuer, audience, identity and
// exact package endpoint. The TLS fixture rejects every upload and checks
// that the fallback credential is unchanged and neither token was logged.
#[test]
fn dry_run_checks_identity_without_publishing() {
    exercise(
        "dry_run_checks_identity_without_publishing",
        "dry-run-exchange",
        None,
    );
}

// Explicit offline mode validates the issuer locally.
#[test]
fn dry_run_keeps_identity_and_registry_offline() {
    exercise(
        "dry_run_keeps_identity_and_registry_offline",
        "dry-run",
        Some("verbose oidc Checked local OIDC configuration without requesting a token (dry-run)"),
    );
}

// publish.js:1276. A provider may fail to construct the request without
// reporting any diagnostic text. Keep the existing fallback credential.
#[test]
fn unknown_issuer_failure_keeps_fallback() {
    exercise(
        "unknown_issuer_failure_keeps_fallback",
        "fallback-unknown",
        Some("verbose oidc Failure with message: Unknown error"),
    );
}

#[test]
fn preview_reports_malformed_issuer_without_exchange() {
    exercise(
        "preview_reports_malformed_issuer_without_exchange",
        "dry-run-url",
        Some("verbose oidc Failure with message: Invalid URL"),
    );
}

#[test]
fn registry_in_manifest_cannot_request_preview_credentials() {
    exercise(
        "registry_in_manifest_cannot_request_preview_credentials",
        "dry-run-implicit",
        Some("verbose oidc Checked local OIDC configuration without requesting a token (dry-run)"),
    );
}
