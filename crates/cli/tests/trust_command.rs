//! npm/cli test/lib/trust-cmd.js. Registry requests stay on loopback.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    net::TcpListener,
    path::Path,
    process::{Command, Output, Stdio},
};
#[path = "support/registry.rs"]
mod registry;

fn run(root: &Path, args: &[&str], answer: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_userconfig", root.join("user.npmrc"))
        .arg("trust")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if !answer.is_empty() {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(answer.as_bytes())
            .unwrap()
    }
    child.wait_with_output().unwrap()
}
fn fixture(repo: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        json!({"name":"@npmcli/test-package","version":"1.0.0","repository":repo}).to_string(),
    )
    .unwrap();
    dir
}

#[test]
fn confirm_and_post() {
    let dir = fixture("https://github.com/npm/cli");
    for (answer, flag, permission) in [
        ("y\n", None, "--allow-publish"),
        ("Y\n", None, "--allow-stage-publish"),
        ("yes\n", None, "--allow-staged-publish"),
        ("", Some("--yes"), "--allow-publish"),
    ] {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        socket.set_nonblocking(true).unwrap();
        let base = format!("http://{}/", socket.local_addr().unwrap());
        let mut args = vec![
            "github",
            permission,
            "--file",
            "workflow.yml",
            "--registry",
            &base,
        ];
        if let Some(flag) = flag {
            args.extend([flag, "--json"])
        } else {
            args.extend([
                "@npmcli/test-package",
                "--repository",
                "npm/cli",
                "--environment=production",
            ])
        }
        let mut policy = json!({"type":"github","claims":{"workflow_ref":{"file":"workflow.yml"},"repository":"npm/cli"},"permissions":[if permission=="--allow-publish"{"createPackage"}else{"createStagedPackage"}]});
        if flag.is_none() {
            policy["claims"]["environment"] = "production".into()
        }
        let mut response = policy.clone();
        response["id"] = "test-id".into();
        let worker = registry::serve(socket, vec![("200 OK", json!([response]))]);
        let out = run(dir.path(), &args, answer);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            worker.join().unwrap(),
            vec![(
                "POST /-/package/@npmcli%2ftest-package/trust".to_owned(),
                json!([policy])
            )]
        );
        let stdout = String::from_utf8(out.stdout).unwrap();
        if flag.is_none() {
            assert!(
                String::from_utf8(out.stderr)
                    .unwrap()
                    .contains("Do you want to proceed?")
            );
            assert!(stdout.contains("type: github\nid: test-id"), "{stdout}");
        } else {
            let value: Value = serde_json::from_str(&stdout).unwrap();
            assert_eq!(value["repository"], "npm/cli");
            assert_eq!(value["id"], "test-id")
        }
    }
}

#[test]
fn cancel_without_sending() {
    let dir = fixture("https://github.com/npm/cli");
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    let base = format!("http://{}/", socket.local_addr().unwrap());
    for (answer, flag) in [
        ("no\n", None),
        ("invalid\n", None),
        ("\n", None),
        ("", Some("--no-yes")),
        ("", Some("--yes=false")),
    ] {
        let mut args = vec![
            "github",
            "--file=workflow.yml",
            "--allow-publish",
            "--registry",
            &base,
        ];
        args.extend(flag);
        let out = run(dir.path(), &args, answer);
        assert!(!out.status.success());
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(error.contains("User cancelled operation"), "{error}");
        assert_eq!(error.contains("Do you want to proceed?"), flag.is_none());
    }
    assert_eq!(
        socket.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn preview_inferred_fields() {
    let dir = fixture("https://github.com/npm/cli");
    let args = [
        "github",
        "--file=workflow.yml",
        "--allow-publish",
        "--dry-run",
    ];
    let out = run(dir.path(), &args, "");
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    for pattern in [
        "package: @npmcli/test-package (from package.json)",
        "repository: npm/cli (from package.json)",
        "https://www.npmjs.com/package/@npmcli/test-package",
        "https://github.com/npm/cli/blob/HEAD/.github/workflows/workflow.yml",
        "permissions: publish",
    ] {
        assert!(text.contains(pattern), "{text}")
    }
    let mut full = args.to_vec();
    full.extend([
        "--repository=owner/new-repo",
        "--registry=https://registry.example.test",
        "--json",
    ]);
    let out = run(dir.path(), &full, "");
    let warning = String::from_utf8(out.stderr).unwrap();
    assert!(
        warning.contains("may not support trusted publishing")
            && warning.contains("differs from provided GitHub repository"),
        "{warning}"
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!({"file":"workflow.yml","package":"@npmcli/test-package","repository":"owner/new-repo","permissions":["createPackage"]})
    );
    let wrong = fixture("https://gitlab.com/npm/cli");
    for (opts, ok) in [(&args[..], false), (&full[..], true)] {
        let out = run(wrong.path(), opts, "");
        assert_eq!(out.status.success(), ok);
        assert!(
            String::from_utf8(out.stderr)
                .unwrap()
                .contains("Repository in package.json is not a GitHub repository")
        );
    }
}

#[test]
fn missing_inputs() {
    let dir = fixture("");
    for (options, pattern) in [
        (vec!["--file=workflow.yml"], "At least one permission"),
        (
            vec!["--allow-publish"],
            "must be specified with the file option",
        ),
        (
            vec!["--allow-publish", "--file=test.js"],
            "must end in .yml or .yaml",
        ),
        (
            vec!["--allow-publish", "--file=workflow.yml"],
            "inferred from the package.json repository field",
        ),
        (
            vec!["other", "--allow-publish", "--file=workflow.yml"],
            "must be specified with repository option",
        ),
    ] {
        let mut args = vec!["github", "--dry-run"];
        args.extend(options);
        let out = run(dir.path(), &args, "");
        assert!(!out.status.success());
        assert!(
            String::from_utf8(out.stderr).unwrap().contains(pattern),
            "{args:?}"
        );
    }
    fs::remove_file(dir.path().join("package.json")).unwrap();
    let out = run(
        dir.path(),
        &[
            "github",
            "--dry-run",
            "--allow-publish",
            "--file=workflow.yml",
        ],
        "",
    );
    assert!(!out.status.success());
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("Package name must be specified")
    );
}

#[test]
fn empty_response() {
    let dir = fixture("https://github.com/npm/cli");
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    let base = format!("http://{}/", socket.local_addr().unwrap());
    let worker = registry::serve(socket, vec![("200 OK", json!([]))]);
    let out = run(dir.path(), &["list", "--registry", &base], "");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        worker.join().unwrap()[0].0,
        "GET /-/package/@npmcli%2ftest-package/trust"
    );
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .contains("No trust configurations found for package (@npmcli/test-package)")
    );
}
