//! npm/cli test/lib/commands/publish.js identity retrieval and fallback.
use super::*;
use crate::Source;
use crate::oidc::{Exchange, Options, SharedConfig};
use serde_json::json;
use std::cell::RefCell;

const URL: &str = "https://issuer.example/id?job=1";
const GITHUB: &[(&str, &str)] = &[
    ("GITHUB_ACTIONS", "true"),
    ("ACTIONS_ID_TOKEN_REQUEST_URL", URL),
    ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "fixture-auth"),
];

#[derive(Default)]
struct Mock {
    issuer: Option<Value>,
    exchange: Option<Result<Value, Failure>>,
    log: RefCell<Vec<String>>,
    calls: RefCell<Vec<String>>,
}

impl Transport for &Mock {
    fn github(&self, url: &Url, auth: &str) -> Option<Value> {
        assert_eq!(auth, "fixture-auth");
        assert_eq!(
            url.as_str(),
            "https://issuer.example/id?job=1&audience=npm%3Aregistry.npmjs.org"
        );
        self.calls.borrow_mut().push("GET".into());
        self.issuer.clone()
    }

    fn exchange(&self, url: &Url, id: &str) -> Result<Value, Failure> {
        assert_eq!(id, "fixture-id");
        assert_eq!(
            url.as_str(),
            "https://registry.npmjs.org/-/npm/v1/oidc/token/exchange/package/@scope%2fexample"
        );
        self.calls.borrow_mut().push("POST".into());
        match self.exchange.as_ref().unwrap() {
            Ok(body) => Ok(body.clone()),
            Err(Failure::Unknown) => Err(Failure::Unknown),
            Err(Failure::Rejected) => Err(Failure::Rejected),
        }
    }

    fn visibility(&self, _: &Url, _: &str) -> Result<bool, VisibilityError> {
        panic!("no public claims")
    }

    fn log(&self, level: &str, text: &str) {
        self.log.borrow_mut().push(format!("{level} oidc {text}"));
    }
}

fn run(vars: &[(&str, &str)], mock: &Mock, calls: &[&str], logs: &[&str]) {
    let config = SharedConfig::default();
    let key = "//registry.npmjs.org/:_authToken";
    config
        .borrow_mut()
        .layers
        .entry(Source::User)
        .or_default()
        .insert(key.into(), vec!["existing-fallback-token".into()]);
    let mut state = Exchange::default();
    let lookup = |key: &str| {
        vars.iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.to_string())
    };
    if let Some(ci) = Ci::detect(lookup, mock) {
        let registry = "https://registry.npmjs.org/";
        let cfg = config.borrow().clone();
        let publisher = ci.publisher(registry, "@scope/example", &cfg).unwrap();
        state.publish(
            &config,
            &Options::default(),
            registry,
            ci.identity(),
            ci.sigstore_available(),
            &*publisher,
        );
    }
    let expected = if logs.is_empty() && !calls.is_empty() {
        "exchange-token"
    } else {
        "existing-fallback-token"
    };
    assert_eq!(config.borrow().get(key), Some(expected));
    assert_eq!(mock.calls.borrow().as_slice(), calls);
    assert_eq!(mock.log.borrow().as_slice(), logs);
    drop(state);
    assert_eq!(config.borrow().get(key), Some("existing-fallback-token"));
}

#[test]
fn no_ci() {
    run(&[("NPM_ID_TOKEN", "ignored")], &Mock::default(), &[], &[]);
}

#[test]
fn github_missing_permissions() {
    run(
        &[
            ("GITHUB_ACTIONS", "true"),
            ("ACTIONS_ID_TOKEN_REQUEST_URL", ""),
        ],
        &Mock::default(),
        &[],
        &["silly oidc Skipped because incorrect permissions for id-token within GitHub workflow"],
    );
}

#[test]
fn missing_id_token() {
    for name in ["GITLAB_CI", "CIRCLECI"] {
        run(
            &[(name, "true"), ("NPM_ID_TOKEN", "")],
            &Mock::default(),
            &[],
            &["silly oidc Skipped because no id_token available"],
        );
    }
}

#[test]
fn invalid_url() {
    let mut vars = GITHUB.to_vec();
    vars[1].1 = "//github.com";
    run(
        &vars,
        &Mock::default(),
        &[],
        &["verbose oidc Failure with message: Invalid URL"],
    );
}

#[test]
fn issuer_failure() {
    run(
        GITHUB,
        &Mock::default(),
        &["GET"],
        &["verbose oidc Failed to fetch id_token from GitHub: received an invalid response"],
    );
}

#[test]
fn issuer_missing_value() {
    run(
        GITHUB,
        &Mock {
            issuer: Some(json!({})),
            ..Mock::default()
        },
        &["GET"],
        &["verbose oidc Failed to fetch id_token from GitHub: missing value"],
    );
}

fn exchange(response: Result<Value, Failure>, logs: &[&str]) {
    run(
        GITHUB,
        &Mock {
            issuer: Some(json!({"value":"fixture-id"})),
            exchange: Some(response),
            ..Mock::default()
        },
        &["GET", "POST"],
        logs,
    );
}

#[test]
fn exchange_rejected() {
    exchange(
        Err(Failure::Rejected),
        &[
            "verbose oidc Failed token exchange request with body message: oidc token exchange failed",
        ],
    );
}

#[test]
fn exchange_error_without_message() {
    exchange(
        Err(Failure::Unknown),
        &["verbose oidc Failed token exchange request with body message: Unknown error"],
    );
}

#[test]
fn missing_exchange_token() {
    exchange(
        Ok(json!({})),
        &["verbose oidc Failed because token exchange was missing the token in the response body"],
    );
}

#[test]
fn github_success() {
    exchange(Ok(json!({"token":"exchange-token"})), &[]);
}

#[test]
fn predefined_identity() {
    for provider in ["GITHUB_ACTIONS", "GITLAB_CI", "CIRCLECI"] {
        run(
            &[(provider, "true"), ("NPM_ID_TOKEN", "fixture-id")],
            &Mock {
                exchange: Some(Ok(json!({"token":"exchange-token"}))),
                ..Mock::default()
            },
            &["POST"],
            &[],
        );
    }
}
