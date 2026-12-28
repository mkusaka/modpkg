//! Ported scenarios from npm/cli/test/lib/commands/{trust,stage}.
//! Registry changes are captured only by disposable loopback listeners.
use serde_json::{Value, json};
use std::{
    fs,
    net::TcpListener,
    path::Path,
    process::{Command, Output},
};

#[path = "support/registry.rs"]
mod registry;

const ID: &str = "12345678-1234-4321-8765-000000000000";

fn command(root: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    cmd.current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_userconfig", root.join("user.npmrc"))
        .args(args);
    cmd
}

fn capture(root: &Path, args: &[&str], route: &str, response: Value) -> (Output, Value) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let registry = format!("http://{}/npm/", server.local_addr().unwrap());
    let mut replies = vec![];
    let stage = route.starts_with("POST /npm/-/stage/package/");
    if stage {
        replies.push(("404 Not Found", json!({})));
    }
    replies.push(("200 OK", response));
    let worker = registry::serve(server, replies);
    let out = command(root, args)
        .args(["--registry", &registry])
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    let mut requests = worker.join().unwrap();
    if stage {
        assert_eq!(requests[0].0, "GET /npm/@demo%2fone");
    }
    let (request, body) = requests.pop().unwrap();
    assert_eq!(request, route);
    (out, body)
}

#[test]
fn stage_upload_approve_and_reject() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"@demo/one","version":"1.2.3"}"#,
    )
    .unwrap();
    let (out, data) = capture(
        root,
        &["stage", "publish", "--json", "--ignore-scripts"],
        "POST /npm/-/stage/package/@demo%2fone",
        json!({"stageId":ID}),
    );
    let info: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(info["@demo/one"]["stageId"], ID);
    assert_eq!(data["dist-tags"]["latest"], "1.2.3");
    assert_eq!(
        data["versions"]["1.2.3"]["dist"]["integrity"],
        info["@demo/one"]["integrity"]
    );
    assert!(!root.join("demo-one-1.2.3.tgz").exists());
    let (out, _) = capture(
        root,
        &["stage", "approve", ID],
        &format!("POST /npm/-/stage/{ID}/approve"),
        json!({}),
    );
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .contains("approved and published")
    );
    let (out, _) = capture(
        root,
        &["stage", "reject", ID],
        &format!("DELETE /npm/-/stage/{ID}"),
        json!({}),
    );
    assert!(String::from_utf8(out.stdout).unwrap().contains("rejected"));
}

#[test]
fn github_claims_and_revoke() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","repository":"https://github.com/org/project.git"}"#,
    )
    .unwrap();
    let expected = json!([{"type":"github","permissions":["createPackage","createStagedPackage"],"claims":{"workflow_ref":{"file":"release.yml"},"repository":"org/project","environment":"staging"}}]);
    let (out, data) = capture(
        root,
        &[
            "trust",
            "github",
            "--file=release.yml",
            "--env=staging",
            "--allow-publish",
            "--allow-stage-publish",
            "--yes",
            "--json",
        ],
        "POST /npm/-/package/demo/trust",
        expected.clone(),
    );
    assert_eq!(data, expected);
    let output: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(output["repository"], "org/project");
    assert_eq!(output["environment"], "staging");
    let (_, body) = capture(
        root,
        &["trust", "revoke", "--id", "my id"],
        "DELETE /npm/-/package/demo/trust/my%20id",
        json!({}),
    );
    assert!(body.is_null());
}

#[test]
fn gitlab_and_circleci_claims() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (_, data) = capture(
        root,
        &[
            "trust",
            "gitlab",
            "demo",
            "--project=org/team/project",
            "--file=.gitlab-ci.yml",
            "--allow-staged-publish",
            "-y",
        ],
        "POST /npm/-/package/demo/trust",
        json!([]),
    );
    assert_eq!(
        data,
        json!([{"type":"gitlab","permissions":["createStagedPackage"],"claims":{"project_path":"org/team/project","ci_config_ref_uri":{"file":".gitlab-ci.yml"}}}])
    );
    let (_, data) = capture(
        root,
        &[
            "trust",
            "circleci",
            "demo",
            "--org-id",
            ID,
            "--project-id",
            ID,
            "--pipeline-definition-id",
            ID,
            "--vcs-origin=github.com/org/repo",
            "--context-id",
            ID,
            "--allow-publish",
            "--yes",
        ],
        "POST /npm/-/package/demo/trust",
        json!([]),
    );
    assert_eq!(
        data[0]["claims"]["oidc.circleci.com/context-ids"],
        json!([ID])
    );
    assert_eq!(
        data[0]["claims"]["oidc.circleci.com/vcs-origin"],
        "github.com/org/repo"
    );
}

#[test]
fn no_implicit_writes_or_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let base = format!("http://{}/", server.local_addr().unwrap());
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(root.join(".npmrc"), format!("registry={base}\nyes=true\n")).unwrap();
    for args in [
        vec!["stage", "publish"],
        vec!["stage", "approve", ID],
        vec!["stage", "reject", ID, "--registry", &base, "--otp=123456"],
        vec![
            "trust",
            "github",
            "--repo=a/b",
            "--file=ci.yml",
            "--allow-publish",
            "--registry",
            &base,
        ],
        vec![
            "trust",
            "github",
            "--repo=a/b",
            "--file=../ci.yml",
            "--allow-publish",
            "--yes",
            "--registry",
            &base,
        ],
        vec![
            "trust",
            "gitlab",
            "--project=a/b",
            "--file=ci.yml",
            "--yes",
            "--registry",
            &base,
        ],
        vec!["trust", "revoke", "--id=..", "--registry", &base],
        vec!["trust", "revoke", "--id=a/../b", "--registry", &base],
        vec!["trust", "revoke", "--id=a%2Fb", "--registry", &base],
        vec!["trust", "revoke", "--id=demo"],
    ] {
        let out = command(root, &args).output().unwrap();
        assert!(!out.status.success(), "{args:?}");
        assert!(!String::from_utf8(out.stderr).unwrap().contains("123456"));
    }
    for args in [
        vec!["stage", "publish", "--dry-run"],
        vec!["stage", "approve", ID, "--dry-run"],
        vec![
            "trust",
            "github",
            "--repo=a/b",
            "--file=ci.yml",
            "--allow-publish",
            "--dry-run",
        ],
        vec!["trust", "revoke", "--id=demo", "--dry-run"],
    ] {
        let out = command(root, &args)
            .args(["--registry", &base])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    assert_eq!(
        server.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

// npm/cli test/lib/commands/trust/{list,revoke}.js. All registry traffic
// stays on the test listener, and no user configuration is loaded.
const PKG: &str = "@npmcli/test-package";
const LIST: &str = "GET /npm/-/package/@npmcli%2ftest-package/trust";

#[test]
fn list_relationships() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let github = json!({
        "id":"test-id-1","type":"github",
        "claims":{"repository":"owner/repo","workflow_ref":{"file":"test.yml"}}
    });
    let gitlab = json!({
        "id":"test-id-2","type":"gitlab",
        "claims":{"project_id":"12345","ref_path":"refs/heads/main","pipeline_source":"push"}
    });
    let (out, _) = capture(root, &["trust", "list", PKG], LIST, json!([github, gitlab]));
    let text = String::from_utf8(out.stdout).unwrap();
    for field in [
        "id: test-id-1",
        "id: test-id-2",
        "type: github",
        "type: gitlab",
    ] {
        assert!(text.contains(field), "{text}");
    }
    fs::write(root.join("package.json"), json!({"name":PKG}).to_string()).unwrap();
    let (out, _) = capture(root, &["trust", "list"], LIST, json!([github]));
    assert!(String::from_utf8_lossy(&out.stdout).contains("repository: owner/repo"));
    let (out, _) = capture(root, &["trust", "list", PKG], LIST, json!([]));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        format!("No trust configurations found for package ({PKG})")
    );
    let (out, _) = capture(
        root,
        &["trust", "list", PKG, "--json"],
        LIST,
        json!([github]),
    );
    let body: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        body,
        json!({"id":"test-id-1","type":"github","repository":"owner/repo","file":"test.yml"})
    );
    let (out, _) = capture(
        root,
        &["trust", "list", "@scope/package"],
        "GET /npm/-/package/@scope%2fpackage/trust",
        json!([github]),
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("file: test.yml"));
}

#[test]
fn list_other_providers() {
    let dir = tempfile::tempdir().unwrap();
    for (response, expected) in [
        (
            json!({"id":"test-id-1","type":"circleci","claims":{
                "oidc.circleci.com/org-id":ID,
                "oidc.circleci.com/vcs-origin":"github.com/owner/repo",
                "oidc.circleci.com/context-ids":[ID]
            }}),
            "vcsOrigin: github.com/owner/repo",
        ),
        (
            json!({"id":"test-id-1","type":"unknown-type","claims":{"extra":"ignored"}}),
            "type: unknown-type",
        ),
    ] {
        let (out, _) = capture(dir.path(), &["trust", "list", PKG], LIST, json!([response]));
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains(expected) && text.contains("id: test-id-1"));
        assert!(!text.contains("ignored"));
    }
}

#[test]
fn missing_package_or_id() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for manifest in [None, Some(r#"{"version":"1.0.0"}"#)] {
        if let Some(value) = manifest {
            fs::write(root.join("package.json"), value).unwrap();
        }
        for args in [&["trust", "list"][..], &["trust", "revoke", "--id", ID]] {
            let out = command(root, args).output().unwrap();
            assert!(!out.status.success(), "{out:?}");
            assert!(String::from_utf8_lossy(&out.stderr).contains(
                "Package name must be specified either as an argument or in the package.json file"
            ));
        }
    }
    let out = command(root, &["trust", "revoke", PKG]).output().unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains(
        "ID of the trusted relationship to revoke must be specified with the --id option"
    ));
}

#[test]
fn revoke_relationships() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), json!({"name":PKG}).to_string()).unwrap();
    let long = "a".repeat(100);
    for (name, escaped, id) in [
        (PKG, "@npmcli%2ftest-package", "test-id-1"),
        ("", "@npmcli%2ftest-package", "test-id-2"),
        ("@scope/package", "@scope%2fpackage", "test-id-scoped"),
        ("test-package", "test-package", "test-id-unscoped"),
        (PKG, "@npmcli%2ftest-package", long.as_str()),
        (
            PKG,
            "@npmcli%2ftest-package",
            "550e8400-e29b-41d4-a716-446655440000",
        ),
    ] {
        let mut args = vec!["trust", "revoke"];
        if !name.is_empty() {
            args.push(name);
        }
        args.extend(["--id", id]);
        let route = format!("DELETE /npm/-/package/{escaped}/trust/{id}");
        let (out, _) = capture(root, &args, &route, json!({}));
        let package = if name.is_empty() { PKG } else { name };
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            format!("Revoked trusted configuration for package {package} with id {id}")
        );
    }
    let out = command(root, &["trust", "revoke", PKG, "--id", ID, "--dry-run"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("Attempting to revoke"));
}

#[test]
fn revoke_with_special_characters_in_id() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        json!({"name": PKG, "version": "1.0.0"}).to_string(),
    )
    .unwrap();
    for (id, encoded) in [
        (
            "test-id/with:special@chars",
            "test-id%2Fwith%3Aspecial%40chars",
        ),
        ("é?a=b#c", "%C3%A9%3Fa%3Db%23c"),
    ] {
        let route = format!("DELETE /npm/-/package/@npmcli%2ftest-package/trust/{encoded}");
        let args = ["trust", "revoke", PKG, "--id", id];
        let (out, _) = capture(dir.path(), &args, &route, json!({}));
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            format!("Revoked trusted configuration for package {PKG} with id {id}")
        );
    }
}

#[test]
fn revoke_registry_errors() {
    let dir = tempfile::tempdir().unwrap();
    for status in ["404 Not Found", "500 Internal Server Error"] {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", server.local_addr().unwrap());
        let worker = registry::serve(server, vec![(status, json!({"error":"failed"}))]);
        let out = command(dir.path(), &["trust", "revoke", PKG, "--id", ID])
            .args(["--registry", &url])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(&status[..3]),
            "{out:?}"
        );
        assert_eq!(
            worker.join().unwrap()[0].0,
            format!("DELETE /-/package/@npmcli%2ftest-package/trust/{ID}")
        );
    }
}

const CIRCLE: [(&str, &str); 4] = [
    ("--org-id", "550e8400-e29b-41d4-a716-446655440000"),
    ("--project-id", "7c9e6679-7425-40de-944b-e07fc1f90ae7"),
    (
        "--pipeline-definition-id",
        "6ba7b810-9dad-11d1-80b4-00c04fd430c8",
    ),
    ("--vcs-origin", "github.com/owner/repo"),
];

#[test]
fn circleci_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let ids = ["123e4567-e89b-12d3-a456-426614174000", ID];
    for count in 0..=2 {
        let mut args = vec!["trust", "circleci", PKG, "--yes", "--allow-publish"];
        let mut claims = json!({});
        for (flag, value) in CIRCLE {
            args.extend([flag, value]);
            claims[format!("oidc.circleci.com/{}", &flag[2..])] = value.into();
        }
        for id in &ids[..count] {
            args.extend(["--context-id", *id]);
        }
        if count != 0 {
            claims["oidc.circleci.com/context-ids"] = json!(&ids[..count]);
        }
        let mut body = json!({"type":"circleci","claims":claims,"permissions":["createPackage"]});
        let route = "POST /npm/-/package/@npmcli%2ftest-package/trust";
        let (_, sent) = capture(tmp.path(), &args, route, json!([]));
        assert_eq!(sent, json!([body]));
        body["id"] = "test-id".into();
        let (out, _) = capture(
            tmp.path(),
            &["trust", "list", PKG, "--json"],
            LIST,
            json!([body]),
        );
        let options: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(options["type"], "circleci");
        assert_eq!(options["id"], "test-id");
        assert_eq!(options["orgId"], CIRCLE[0].1);
        assert_eq!(options["projectId"], CIRCLE[1].1);
        assert_eq!(options["pipelineDefinitionId"], CIRCLE[2].1);
        assert_eq!(options["vcsOrigin"], CIRCLE[3].1);
        if count == 0 {
            assert!(options.get("contextIds").is_none());
        } else {
            assert_eq!(options["contextIds"], json!(&ids[..count]));
        }
    }
}

#[test]
fn circleci_required_options() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), r#"{"version":"1.0.0"}"#).unwrap();
    let reject = |args: &[&str], expected: &str| {
        let out = command(root, args).output().unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(expected),
            "{out:?}"
        );
    };
    for (missing, _) in CIRCLE {
        let mut args = vec!["trust", "circleci", PKG, "--yes", "--allow-publish"];
        for (flag, value) in CIRCLE {
            if flag != missing {
                args.extend([flag, value]);
            }
        }
        reject(&args, &format!("{} is required", &missing[2..]));
    }
    let mut args = vec!["trust", "circleci", "--yes", "--allow-publish"];
    for (flag, value) in CIRCLE {
        args.extend([flag, value]);
    }
    reject(
        &args,
        "Package name must be specified either as an argument or in package.json file",
    );
    for (key, bad, message) in [
        ("--org-id", "bad", "org-id must be a valid UUID"),
        (
            "--vcs-origin",
            "missing",
            "vcs-origin must be in format 'provider/owner/repo'",
        ),
        (
            "--vcs-origin",
            "https://github.com/owner/repo",
            "vcs-origin must not include a scheme",
        ),
    ] {
        let mut args = vec!["trust", "circleci", PKG, "--yes", "--allow-publish"];
        for (flag, value) in CIRCLE {
            args.extend([flag, if key == flag { bad } else { value }]);
        }
        reject(&args, message);
    }
}
