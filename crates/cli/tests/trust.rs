//! Ported scenarios from npm/cli/test/lib/commands/{trust,stage}.
//! Registry changes are captured only by disposable loopback listeners.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Output},
    thread,
    time::{Duration, Instant},
};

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
    let worker = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(6);
        let stream = loop {
            if let Ok((stream, _)) = server.accept() {
                break stream;
            }
            assert!(Instant::now() < deadline, "missing loopback request");
            thread::sleep(Duration::from_millis(5));
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut socket = BufReader::new(stream);
        let mut line = String::new();
        socket.read_line(&mut line).unwrap();
        let mut length = 0;
        loop {
            let mut header = String::new();
            assert!(socket.read_line(&mut header).unwrap() > 0);
            let header = header.to_ascii_lowercase();
            if header == "\r\n" {
                break;
            }
            assert!(!header.starts_with("authorization:") && !header.starts_with("npm-otp:"));
            if let Some(v) = header.strip_prefix("content-length:") {
                length = v.trim().parse().unwrap()
            }
        }
        let mut data = vec![0; length];
        socket.read_exact(&mut data).unwrap();
        let response = response.to_string();
        write!(
            socket.get_mut(),
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len()
        )
        .unwrap();
        (line, data)
    });
    let out = command(root, args)
        .args(["--registry", &registry])
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    let (request, body) = worker.join().unwrap();
    assert_eq!(request, format!("{route} HTTP/1.1\r\n"));
    (
        out,
        if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body).unwrap()
        },
    )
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
