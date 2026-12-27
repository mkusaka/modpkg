//! npm/cli test/lib/commands/stage/index.js. Upload only to a loopback fixture.
#[path = "support/registry.rs"]
mod registry;
use serde_json::{Value, json};
use std::{fs, net::TcpListener, path::Path, process::Command};
const NAME: &str = "@npmcli/test-package";
fn package() -> Value {
    json!({"name":NAME,"description":"npm test package","version":"1.0.0"})
}
fn invoke(
    root: &Path,
    pkg: Value,
    args: &[&str],
    reply: Option<Value>,
    ok: bool,
) -> (String, String) {
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let worker = reply.map(|value| {
        registry::serve(
            listener.try_clone().unwrap(),
            vec![("404 Not Found", json!({})), ("201 Created", value)],
        )
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            cmd.env_remove(key);
        }
    }
    let out = cmd
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("NO_PROXY", "*")
        .args(["stage", "publish", "--registry", &url])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?}: {out:?}");
    if let Some(worker) = worker {
        let calls = worker.join().unwrap();
        assert_eq!(calls[0].0, "GET /@npmcli%2ftest-package");
        assert_eq!(calls[1].0, "POST /-/stage/package/@npmcli%2ftest-package");
        assert_eq!(calls[1].1["name"], NAME);
    }
    listener.set_nonblocking(true).unwrap();
    assert!(listener.accept().is_err());
    (
        String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
        String::from_utf8(out.stderr).unwrap(),
    )
}
#[test]
fn stage_directory() {
    for args in [&[][..], &["."], &["--foreground-scripts=false"]] {
        let root = tempfile::tempdir().unwrap();
        let (text, log) = invoke(root.path(), package(), args, Some(json!({})), true);
        assert_eq!(text, "+ @npmcli/test-package@1.0.0 (staged)\n");
        assert!(log.contains("Staging to ") && log.contains("has been staged with tag latest"));
    }
}
#[test]
fn stage_identifier() {
    let root = tempfile::tempdir().unwrap();
    for response in [json!({}), json!({"stageId":"abc-123"})] {
        let (text, _) = invoke(
            root.path(),
            package(),
            &["--json"],
            Some(response.clone()),
            true,
        );
        let output: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(output[NAME]["name"], NAME);
        assert_eq!(output[NAME]["version"], "1.0.0");
        assert_eq!(output[NAME].get("stageId"), response.get("stageId"));
    }
    let (text, _) = invoke(
        root.path(),
        package(),
        &[],
        Some(json!({"stageId":"abc-123"})),
        true,
    );
    assert_eq!(
        text,
        "+ @npmcli/test-package@1.0.0 (staged with id abc-123)\n"
    );
    let (_, log) = invoke(
        root.path(),
        package(),
        &[],
        Some(json!({"stageId":"bad\nid"})),
        false,
    );
    assert!(log.contains("invalid stage ID"));
}
#[test]
fn stage_preview() {
    let root = tempfile::tempdir().unwrap();
    let (text, log) = invoke(root.path(), package(), &["--dry-run"], None, true);
    assert_eq!(text, "+ @npmcli/test-package@1.0.0 (staged)\n");
    assert!(
        log.lines()
            .any(|l| l.contains("Staging to ") && l.contains("(dry-run)")),
        "{log}"
    );
    assert!(
        log.lines()
            .any(|l| l.contains("requires you to be logged in") && l.contains("(dry-run)")),
        "{log}"
    );
}
#[test]
fn stage_errors() {
    let root = tempfile::tempdir().unwrap();
    let (_, log) = invoke(root.path(), package(), &["--tag", "1.0.0"], None, false);
    assert!(
        log.contains("Tag name must not be a valid SemVer range"),
        "{log}"
    );
    let mut pkg = package();
    pkg["private"] = true.into();
    let (_, log) = invoke(root.path(), pkg, &[], None, false);
    assert!(log.contains("EPRIVATE"), "{log}");
}
#[test]
fn stage_lifecycle() {
    let root = tempfile::tempdir().unwrap();
    let mut pkg = package();
    pkg["scripts"] = json!({"prepublishOnly":"exit 1","publish":"exit 1","postpublish":"exit 1"});
    let (text, _) = invoke(
        root.path(),
        pkg.clone(),
        &["--ignore-scripts"],
        Some(json!({})),
        true,
    );
    assert!(text.contains("(staged)"));
    for event in ["prepublishOnly", "publish", "postpublish"] {
        pkg["scripts"][event] = format!(
            "node -e \"require('fs').writeFileSync('scripts-{}','ok')\"",
            event.to_lowercase()
        )
        .into();
    }
    invoke(root.path(), pkg, &[], Some(json!({})), true);
    for event in ["prepublishonly", "publish", "postpublish"] {
        assert_eq!(
            fs::read_to_string(root.path().join(format!("scripts-{event}"))).unwrap(),
            "ok"
        );
    }
}
#[test]
fn stage_corrections() {
    let root = tempfile::tempdir().unwrap();
    let (_, log) = invoke(
        root.path(),
        json!({"name":NAME,"version":"1.0.0","repository":"github:user/repo"}),
        &[],
        Some(json!({})),
        true,
    );
    assert!(
        log.contains("auto-corrected") && log.contains("errors corrected"),
        "{log}"
    );
}
