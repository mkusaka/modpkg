//! npm/cli test/lib/commands/publish.js:1424,1934,2033.
//! Child processes isolate HOME and cwd. No provider URLs are consulted.
use super::execute_with_source;
use modpkg_config::{
    Config,
    oidc::{
        Identity, Provider,
        publish::{PublishSource, Publisher, VisibilityError},
    },
};
use std::{cell::RefCell, process::Command};

struct Source<'a> {
    case: &'a str,
    registry: &'a str,
    exchanges: RefCell<Vec<String>>,
    logs: RefCell<Vec<String>>,
}

struct Package<'a> {
    name: &'a str,
    source: &'a Source<'a>,
}

impl PublishSource for Source<'_> {
    fn identity(&self) -> Identity<'_> {
        Identity {
            provider: Provider::Github {
                request_permitted: true,
            },
            token: None,
        }
    }

    fn publisher<'a>(
        &'a self,
        registry: &'a str,
        name: &'a str,
        config: &'a Config,
    ) -> Result<Box<dyn Publisher + 'a>, String> {
        assert_eq!(registry, self.registry);
        let key = format!("{}:_authToken", &registry[6..]);
        assert_eq!(
            config.get(&key),
            (self.case != "missing").then_some("existing-fallback")
        );
        Ok(Box::new(Package { name, source: self }))
    }
}

impl Publisher for Package<'_> {
    fn request(&self, audience: &str) -> Option<String> {
        assert_eq!(audience, "npm:127.0.0.1");
        let id = match self.source.case {
            "message" | "unknown" => {
                "fixture.eyJyZXBvc2l0b3J5X3Zpc2liaWxpdHkiOiJwdWJsaWMifQ.fixture"
            }
            "missing" | "fallback" => "private-fixture",
            broken => broken,
        };
        Some(id.to_owned())
    }

    fn exchange(&self, identity: &str) -> std::io::Result<Option<String>> {
        self.source.exchanges.borrow_mut().push(self.name.into());
        if self.source.case.starts_with('x') {
            assert_eq!(identity, self.source.case);
        }
        match self.name {
            "workspace-a" => Ok(Some("first-exchange".into())),
            "workspace-b" => Err(std::io::ErrorKind::NotFound.into()),
            "@npmcli/test-package" => Ok(Some("fixture-exchange".into())),
            _ => panic!("unexpected package"),
        }
    }

    fn visibility(&self) -> Result<bool, VisibilityError> {
        match self.source.case {
            "message" => Err(VisibilityError::Message("Valid error".into())),
            "unknown" => Err(VisibilityError::Unknown),
            _ => panic!("unexpected visibility request"),
        }
    }

    fn verbose(&self, message: &str) {
        self.source
            .logs
            .borrow_mut()
            .push(format!("verbose oidc {message}"));
    }
}

mod provider;

fn registry_for(test: &str, case: &str) -> Option<String> {
    let Ok(registry) = std::env::var("MODPKG_TEST_PUBLISH_REGISTRY") else {
        let result = Command::new("python3")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .arg("../../tools/publish-exchange.py")
            .arg(std::env::current_exe().unwrap())
            .args([test, case])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return None;
    };
    Some(registry)
}

fn exercise(test: &str, case: &str) {
    let Some(registry) = registry_for(test, case) else {
        return;
    };
    let port = registry
        .strip_prefix("https://127.0.0.1:")
        .and_then(|url| url.strip_suffix("/team/"))
        .unwrap()
        .parse::<u16>()
        .unwrap();
    assert_eq!(registry, format!("https://127.0.0.1:{port}/team/"));
    let source = Source {
        case,
        registry: &registry,
        exchanges: RefCell::default(),
        logs: RefCell::default(),
    };
    let mut args = vec![
        "--ignore-scripts".into(),
        "--registry".into(),
        registry.clone(),
    ];
    let workspaces = matches!(case, "missing" | "fallback");
    if workspaces {
        args.push("--workspaces".into());
    }
    let result = execute_with_source(&args, false, false, Some(&source));
    if case == "missing" {
        assert!(result.unwrap_err().starts_with("ENEEDAUTH"));
    } else {
        result.unwrap();
    }
    let names = source.exchanges.into_inner();
    if workspaces {
        assert_eq!(names, ["workspace-a", "workspace-b"]);
    } else {
        assert_eq!(names, ["@npmcli/test-package"]);
    }
    let logs = source.logs.into_inner();
    match case {
        "message" => assert_eq!(
            logs,
            ["verbose oidc Failed to set provenance with message: Valid error"]
        ),
        "unknown" => assert_eq!(
            logs,
            ["verbose oidc Failed to set provenance with message: Unknown error"]
        ),
        _ => assert!(logs.is_empty()),
    }
}

#[test]
fn workspace_exchange_failure_restores_fallback() {
    exercise("workspace_exchange_failure_restores_fallback", "fallback");
}

#[test]
fn workspace_exchange_failure_requires_auth() {
    exercise("workspace_exchange_failure_requires_auth", "missing");
}

#[test]
fn broken_jwt_three_parts() {
    exercise("broken_jwt_three_parts", "x.invalid-jwt.x");
}

#[test]
fn broken_jwt_empty_signature() {
    exercise("broken_jwt_empty_signature", "x.invalid-jwt.");
}

#[test]
fn broken_jwt_two_parts() {
    exercise("broken_jwt_two_parts", "x.invalid-jwt");
}

#[test]
fn broken_jwt_empty_payload() {
    exercise("broken_jwt_empty_payload", "x.");
}

#[test]
fn broken_jwt_no_separator() {
    exercise("broken_jwt_no_separator", "x");
}

#[test]
fn visibility_error_message() {
    exercise("visibility_error_message", "message");
}

#[test]
fn visibility_error_unknown() {
    exercise("visibility_error_unknown", "unknown");
}
