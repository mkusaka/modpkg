//! npm/cli test/lib/commands/trust/{github,gitlab}.js (ISC).
//! The CLI sends requests only to a disposable loopback registry. Unlike
//! the upstream HTTPS mock, this HTTP fixture must not receive credentials.
use serde_json::{Value, json};
use std::{
    fs,
    net::TcpListener,
    process::{Command, Output},
};

#[path = "support/registry.rs"]
mod registry;

const PACKAGE: &str = "@npmcli/test-package";
const ROUTE: &str = "/-/package/@npmcli%2ftest-package/trust";

fn run(server: &TcpListener, action: &str, args: &[&str]) -> Output {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        json!({"name":PACKAGE,"version":"1.0.0"}).to_string(),
    )
    .unwrap();
    let registry = format!("http://{}/", server.local_addr().unwrap());
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_fetch_retries", "0")
        .env("npm_config_fetch_timeout", "3000")
        .env("npm_config_userconfig", root.join("user.npmrc"))
        .env("npm_config_globalconfig", root.join("global.npmrc"))
        .args(["trust", action, PACKAGE])
        .args(args)
        .args(["--registry", &registry])
        .output()
        .unwrap()
}

fn create(provider: &str, file: &str, entity: &str, environment: bool, claims: Value) {
    let flag = if provider == "github" {
        "--repository"
    } else {
        "--project"
    };
    let mut args = vec!["--yes", "--file", file, flag, entity, "--allow-publish"];
    if environment {
        args.extend(["--environment", "production"]);
    }
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let worker = registry::serve(server.try_clone().unwrap(), vec![("200 OK", json!([]))]);
    let output = run(&server, provider, &args);
    assert!(output.status.success(), "{output:?}");
    let body = json!([{"type":provider, "claims":claims, "permissions":["createPackage"]}]);
    assert_eq!(worker.join().unwrap(), [(format!("POST {ROUTE}"), body)]);
}

#[test]
fn github_all_options() {
    create(
        "github",
        "workflow.yml",
        "owner/repo",
        true,
        json!({
            "repository":"owner/repo",
            "workflow_ref":{"file":"workflow.yml"},
            "environment":"production"
        }),
    );
}

#[test]
fn gitlab_all_options() {
    create(
        "gitlab",
        ".gitlab-ci.yml",
        "group/subgroup/repo",
        true,
        json!({
            "project_path":"group/subgroup/repo",
            "ci_config_ref_uri":{"file":".gitlab-ci.yml"},
            "environment":"production"
        }),
    );
}

#[test]
fn github_without_environment() {
    create(
        "github",
        "workflow.yml",
        "owner/repo",
        false,
        json!({"repository":"owner/repo","workflow_ref":{"file":"workflow.yml"}}),
    );
}

#[test]
fn gitlab_without_environment() {
    create(
        "gitlab",
        ".gitlab-ci.yml",
        "group/repo",
        false,
        json!({"project_path":"group/repo","ci_config_ref_uri":{"file":".gitlab-ci.yml"}}),
    );
}

fn rejected(provider: &str, file: &str, flag: &str, entity: &str, message: &str) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let output = run(
        &server,
        provider,
        &["--yes", "--file", file, flag, entity, "--allow-publish"],
    );
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains(message), "{error}");
    assert_eq!(
        server.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn github_invalid_repository() {
    rejected(
        "github",
        "workflow.yml",
        "--repository",
        "invalid",
        "must be specified in the format owner/repository",
    );
}

#[test]
fn gitlab_invalid_project() {
    rejected(
        "gitlab",
        ".gitlab-ci.yml",
        "--project",
        "invalid",
        "must be specified in the format group/project or group/subgroup/project",
    );
}

#[test]
fn github_file_as_path() {
    rejected(
        "github",
        ".github/workflows/ci.yml",
        "--repository",
        "owner/repo",
        "must be just a file not a path",
    );
}

#[test]
fn gitlab_file_as_path() {
    rejected(
        "gitlab",
        ".gitlab/ci.yml",
        "--project",
        "group/repo",
        "must be just a file not a path",
    );
}

fn options(response: Value) -> Value {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let worker = registry::serve(server.try_clone().unwrap(), vec![("200 OK", response)]);
    let output = run(&server, "list", &["--json"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        worker.join().unwrap(),
        [(format!("GET {ROUTE}"), Value::Null)]
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn github_body_to_options() {
    let result = options(json!({
        "id":"test-id","type":"github",
        "claims":{
            "repository":"owner/repo",
            "workflow_ref":{"file":"test.yml"},
            "environment":"prod"
        }
    }));
    assert_eq!(
        result,
        json!({
            "id":"test-id","type":"github","file":"test.yml",
            "repository":"owner/repo","environment":"prod"
        })
    );
}

#[test]
fn gitlab_body_to_options() {
    let result = options(json!({
        "id":"test-id","type":"gitlab",
        "claims":{
            "project_path":"group/repo",
            "ci_config_ref_uri":{"file":".gitlab-ci.yml"},
            "environment":"prod"
        }
    }));
    assert_eq!(
        result,
        json!({
            "id":"test-id","type":"gitlab","file":".gitlab-ci.yml",
            "project":"group/repo","environment":"prod"
        })
    );
}
