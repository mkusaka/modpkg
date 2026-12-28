//! Offline policy cases from npm/cli test/lib/commands/publish.js.
use super::*;
use serde_json::json;
use std::cell::{Cell, RefCell};

const REGISTRY: &str = "https://registry.example/";
const KEY: &str = "//registry.example/:_authToken";
const GITHUB: Provider = Provider::Github {
    request_permitted: true,
};

#[derive(Default)]
struct Fixture {
    id: String,
    public: bool,
    fail_exchange: bool,
    response: Option<&'static str>,
    error: RefCell<Option<VisibilityError>>,
    checked: Cell<bool>,
    log: RefCell<String>,
}

impl Publisher for Fixture {
    fn request(&self, audience: &str) -> Option<String> {
        assert_eq!(audience, "npm:registry.example");
        Some(self.id.clone())
    }

    fn exchange(&self, identity: &str) -> std::io::Result<Option<String>> {
        assert_eq!(identity, self.id);
        if self.fail_exchange {
            return Err(std::io::Error::other("registry unavailable"));
        }
        Ok(Some(self.response.unwrap_or("fixture-exchange").into()))
    }

    fn visibility(&self) -> Result<bool, VisibilityError> {
        assert!(!self.checked.replace(true));
        match self.error.take() {
            Some(error) => Err(error),
            None => Ok(self.public),
        }
    }

    fn verbose(&self, message: &str) {
        *self.log.borrow_mut() = message.to_owned();
    }
}

fn fixture(visibility: &str) -> Fixture {
    let claims = json!({
        "project_visibility": visibility,
        "repository_visibility": visibility
    });
    let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
    Fixture {
        id: format!("fixture.{payload}.unused"),
        public: true,
        ..Default::default()
    }
}

fn check(
    data: &Fixture,
    provider: Provider,
    sigstore: bool,
    explicit: Option<bool>,
    enabled: bool,
    queried: bool,
) {
    let cfg = SharedConfig::default();
    let opts = Options::default();
    let mut state = Exchange::default();
    let set = |key: &str, value: Value| {
        let raw = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned);
        cfg.borrow_mut()
            .layers
            .entry(Source::Cli)
            .or_default()
            .insert(key.into(), vec![raw]);
        opts.borrow_mut().insert(key.into(), value);
    };
    set(KEY, json!("fallback"));
    if let Some(value) = explicit {
        set("provenance", json!(value));
    }
    let identity = Identity {
        provider,
        token: matches!(provider, Provider::Gitlab | Provider::Circle).then_some(data.id.as_str()),
    };
    assert_eq!(
        state.publish(&cfg, &opts, REGISTRY, identity, sigstore, data),
        !data.fail_exchange
    );
    let token = if data.fail_exchange {
        "fallback"
    } else {
        "fixture-exchange"
    };
    assert_eq!(cfg.borrow().get(KEY), Some(token));
    assert_eq!(opts.borrow()[KEY], token);
    assert_eq!(
        opts.borrow().get("provenance") == Some(&json!(true)),
        enabled
    );
    assert_eq!(data.checked.get(), queried);
    assert_eq!(
        cfg.borrow().get("provenance"),
        explicit.map(|value| if value { "true" } else { "false" })
    );
    drop(state);
    assert_eq!(cfg.borrow().get(KEY), Some("fallback"));
}

#[test]
fn public_providers() {
    check(&fixture("public"), GITHUB, false, None, true, true);
    check(&fixture("public"), Provider::Gitlab, true, None, true, true);
    check(
        &fixture("public"),
        Provider::Gitlab,
        false,
        None,
        false,
        false,
    );
    check(
        &fixture("public"),
        Provider::Circle,
        true,
        None,
        false,
        false,
    );
}

#[test]
fn explicit_config_wins() {
    for value in [true, false] {
        check(&fixture("public"), GITHUB, false, Some(value), value, false);
    }
}

#[test]
fn private_package_or_repository() {
    let mut data = fixture("public");
    data.public = false;
    check(&data, GITHUB, false, None, false, true);
    check(&fixture("private"), GITHUB, false, None, false, false);
}

#[test]
fn failed_exchange_preserves_fallback() {
    let mut data = fixture("public");
    data.fail_exchange = true;
    check(&data, GITHUB, false, None, false, false);
}

#[test]
fn broken_identity_hints() {
    for id in [
        "x.invalid-jwt.x",
        "x.invalid-jwt.",
        "x.invalid-jwt",
        "x.",
        "x",
    ] {
        let data = Fixture {
            id: id.into(),
            ..Default::default()
        };
        check(&data, GITHUB, false, None, false, false);
    }
}

#[test]
fn visibility_failure_preserves_exchange() {
    for (error, message) in [
        (
            VisibilityError::Message("Valid error".into()),
            "Valid error",
        ),
        (VisibilityError::Unknown, "Unknown error"),
    ] {
        let data = fixture("public");
        data.error.replace(Some(error));
        check(&data, GITHUB, false, None, false, true);
        assert_eq!(
            *data.log.borrow(),
            format!("Failed to set provenance with message: {message}")
        );
    }
}

#[test]
fn workspace_file_disables_inference() {
    let cfg = SharedConfig::default();
    let mut state = Exchange::default();
    for file in [false, true] {
        let data = fixture("public");
        let opts = Options::default();
        if file {
            opts.borrow_mut()
                .insert("provenanceFile".into(), "bundle.json".into());
        }
        let identity = Identity {
            provider: GITHUB,
            token: None,
        };
        assert!(state.publish(&cfg, &opts, REGISTRY, identity, false, &data));
        assert_eq!(opts.borrow().contains_key("provenance"), !file);
        assert_eq!(data.checked.get(), !file);
        assert!(cfg.borrow().get("provenance").is_none());
    }
}

// npm/cli publish.js:1424,1479. Use one Exchange across all package
// operations, as the workspace command does with flattened options.
fn sequence(fallback: Option<&str>) {
    let cfg = SharedConfig::default();
    if let Some(value) = fallback {
        cfg.borrow_mut()
            .layers
            .entry(Source::User)
            .or_default()
            .insert(KEY.into(), vec![value.into()]);
    }
    let mut exchange = Exchange::default();
    let mut sent = Vec::new();
    let mut previous = Options::default();
    for (package, response) in [
        ("workflow-one", Some("first-exchange")),
        ("workflow-two", None),
        ("workflow-three", Some("third-exchange")),
    ] {
        let mut data = fixture("private");
        data.response = response;
        data.fail_exchange = response.is_none();
        let opts = Options::default();
        if let Some(value) = cfg.borrow().get(KEY) {
            opts.borrow_mut().insert(KEY.into(), value.into());
        }
        let identity = Identity {
            provider: GITHUB,
            token: None,
        };
        let success = exchange.publish(&cfg, &opts, REGISTRY, identity, false, &data);
        assert_eq!(success, response.is_some());
        assert!(!data.checked.get());
        let expected = response.or(fallback);
        assert_eq!(cfg.borrow().get(KEY), expected);
        assert_eq!(opts.borrow().get(KEY).and_then(Value::as_str), expected);
        if package == "workflow-two" {
            assert_eq!(previous.borrow().get(KEY).and_then(Value::as_str), fallback);
        }
        if let Some(value) = expected {
            sent.push((package, value));
        }
        previous = opts;
    }
    drop(exchange);
    assert_eq!(cfg.borrow().get(KEY), fallback);
    assert_eq!(previous.borrow().get(KEY).and_then(Value::as_str), fallback);
    assert_eq!(sent[0], ("workflow-one", "first-exchange"));
    assert_eq!(sent.last(), Some(&("workflow-three", "third-exchange")));
    if let Some(value) = fallback {
        assert_eq!(sent[1], ("workflow-two", value));
        assert_eq!(sent.len(), 3);
    } else {
        assert_eq!(sent.len(), 2);
    }
}

#[test]
fn workspace_exchange_restores_user_config() {
    sequence(Some("user-fallback"));
}

#[test]
fn sequential_exchange_recovers_without_carrying_previous_identity() {
    sequence(None);
}
