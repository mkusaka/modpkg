//! npm/cli test/lib/commands/dist-tag.js using a disposable registry.
#[path = "support/registry.rs"]
mod registry;
use serde_json::{Value, json};
use std::{fs, net::TcpListener, path::Path, process::Command};
const PKG: &str = "@scoped/pkg";
const OTHER: &str = "@scoped/another";
const VERSION: &str = "@scoped/another@7.7.7";
const URL: &str = "/-/package/@scoped%2fanother/dist-tags";
const LOCAL: &str = "a: 0.0.1\nb: 0.5.0\nlatest: 1.0.0\n";
const NAMED: &str = "a: 0.0.2\nb: 0.6.0\nlatest: 2.0.0\n";
fn tags() -> Value {
    json!({"latest":"1.0.0","a":"0.0.1","b":"0.5.0"})
}
fn another() -> Value {
    json!({"latest":"2.0.0","a":"0.0.2","b":"0.6.0"})
}
fn invoke(
    dir: &Path,
    args: &[&str],
    replies: Vec<Value>,
    ok: bool,
) -> (String, String, Vec<(String, Value)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = registry::serve(
        listener,
        replies.into_iter().map(|v| ("200 OK", v)).collect(),
    );
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("NO_PROXY", "*")
        .env("npm_config_loglevel", "verbose")
        .args(["dist-tag", "--registry", &url, "--fetch-retries=0"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.success(), ok, "{args:?}: {output:?}");
    if !ok {
        assert_eq!(output.status.code(), Some(1));
    }
    let text = |v| String::from_utf8(v).unwrap().replace("\r\n", "\n");
    (
        text(output.stdout),
        text(output.stderr),
        server.join().unwrap(),
    )
}
#[test]
fn list_local_and_named() {
    let d = tempfile::tempdir().unwrap();
    fs::write(
        d.path().join("package.json"),
        json!({"name":PKG}).to_string(),
    )
    .unwrap();
    for args in [vec![], vec!["ls"]] {
        let (out, _, req) = invoke(d.path(), &args, vec![tags()], true);
        assert_eq!(out, LOCAL);
        assert_eq!(req[0].0, "GET /-/package/@scoped%2fpkg/dist-tags");
    }
    for args in [vec!["ls", OTHER], vec![OTHER]] {
        let (out, _, req) = invoke(d.path(), &args, vec![another()], true);
        assert_eq!(out, NAMED);
        assert_eq!(req[0].0, format!("GET {URL}"));
    }
}
#[test]
fn invalid_usage_and_tag() {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("package.json"), r#"{"version":"1.0.0"}"#).unwrap();
    for args in [
        vec!["ls", "--global"],
        vec!["borked", PKG],
        vec!["ls"],
        vec!["add", VERSION, "--tag="],
        vec!["add"],
        vec!["rm"],
    ] {
        let (_, err, _) = invoke(d.path(), &args, vec![], false);
        assert!(err.contains("EUSAGE"), "{err}");
    }
    let (_, err, _) = invoke(d.path(), &["add", "@tag"], vec![], false);
    assert!(err.contains("EINVALIDTAGNAME"), "{err}");
    let (_, err, _) = invoke(d.path(), &["add", VERSION, "1.0.0"], vec![], false);
    assert!(
        err.contains("Tag name must not be a valid SemVer range: 1.0.0"),
        "{err}"
    );
    assert!(
        err.contains("dist-tag add 1.0.0 to @scoped/another@7.7.7"),
        "{err}"
    );
}
#[test]
fn missing_package_diagnostic() {
    let d = tempfile::tempdir().unwrap();
    let (_, err, _) = invoke(d.path(), &["ls", "foo"], vec![json!({})], false);
    let lines = err
        .lines()
        .filter_map(|s| s.strip_prefix("mod error dist-tag ls "))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        lines,
        "Couldn't get dist-tag data for Result {\n  type: 'range',\n  registry: true,\n  where: undefined,\n  raw: 'foo',\n  name: 'foo',\n  escapedName: 'foo',\n  scope: undefined,\n  rawSpec: '*',\n  saveSpec: null,\n  fetchSpec: '*',\n  gitRange: undefined,\n  gitCommittish: undefined,\n  gitSubdir: undefined,\n  hosted: undefined\n}"
    );
    assert!(err.contains("No dist-tags found for foo"));
}
fn workspaces(failing: bool) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let mut members = vec!["workspace-a", "workspace-b", "workspace-c"];
    if failing {
        members.push("workspace-d");
    }
    for name in &members {
        let dir = d.path().join(name);
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("package.json"),
            json!({"name":name,"version":"1.0.0"}).to_string(),
        )
        .unwrap();
    }
    fs::write(
        d.path().join("package.json"),
        json!({"name":"root","version":"1.0.0","workspaces":members}).to_string(),
    )
    .unwrap();
    d
}
#[test]
fn list_workspaces() {
    let d = workspaces(false);
    let replies = vec![
        json!({"latest":"1.0.0","latest-a":"1.0.0"}),
        json!({"latest":"2.0.0","latest-b":"2.0.0"}),
        json!({"latest":"3.0.0","latest-c":"3.0.0"}),
    ];
    let expected = "workspace-a:\nlatest-a: 1.0.0\nlatest: 1.0.0\nworkspace-b:\nlatest-b: 2.0.0\nlatest: 2.0.0\nworkspace-c:\nlatest-c: 3.0.0\nlatest: 3.0.0\n";
    for mut args in [
        vec![],
        vec!["."],
        vec![".@"],
        vec![".@1"],
        vec!["list"],
        vec!["list", "."],
        vec!["list", ".@"],
        vec!["list", ".@1"],
    ] {
        args.push("--workspaces");
        let (out, _, req) = invoke(d.path(), &args, replies.clone(), true);
        assert_eq!(out, expected);
        for (i, name) in ["workspace-a", "workspace-b", "workspace-c"]
            .iter()
            .enumerate()
        {
            assert_eq!(req[i].0, format!("GET /-/package/{name}/dist-tags"));
        }
    }
    let (out, _, _) = invoke(
        d.path(),
        &["-w", "workspace-a"],
        vec![replies[0].clone()],
        true,
    );
    assert_eq!(out, "workspace-a:\nlatest-a: 1.0.0\nlatest: 1.0.0\n");
    let (out, log, _) = invoke(d.path(), &["list", PKG, "--workspaces"], vec![tags()], true);
    assert_eq!(out, LOCAL);
    assert!(log.contains("Ignoring workspaces for specified package"));
    let d = workspaces(true);
    let mut replies = replies;
    replies.push(Value::Null);
    let (out, log, _) = invoke(d.path(), &["--workspaces"], replies, false);
    assert_eq!(out, format!("{expected}workspace-d:\n"));
    assert!(
        log.contains("Couldn't get dist-tag data for Result {")
            && log.contains("name: 'workspace-d',"),
        "{log}"
    );
}
#[test]
fn add_and_remove_tags() {
    let d = tempfile::tempdir().unwrap();
    let (out, _, req) = invoke(
        d.path(),
        &["add", VERSION, "c"],
        vec![another(), json!({})],
        true,
    );
    assert_eq!(out, "+c: @scoped/another@7.7.7\n");
    assert_eq!(req[0].0, format!("GET {URL}"));
    assert_eq!(req[1], (format!("PUT {URL}/c"), json!("7.7.7")));
    let (out, log, _) = invoke(
        d.path(),
        &["set", "@scoped/another@0.6.0", "b"],
        vec![another()],
        true,
    );
    assert_eq!(out, "");
    assert!(
        log.contains("dist-tag add b to @scoped/another@0.6.0")
            && log.contains("dist-tag add b is already set to version 0.6.0"),
        "{log}"
    );
    let mut tagged = another();
    tagged["c"] = "7.7.7".into();
    let (out, log, req) = invoke(d.path(), &["rm", OTHER, "c"], vec![tagged, json!({})], true);
    assert_eq!(out, "-c: @scoped/another@7.7.7\n");
    assert_eq!(req[1], (format!("DELETE {URL}/c"), Value::Null));
    assert!(log.contains("dist-tag del c from @scoped/another"));
    let (_, log, _) = invoke(
        d.path(),
        &["rm", OTHER, "nonexistent"],
        vec![another()],
        false,
    );
    assert!(
        log.contains("dist-tag del nonexistent from @scoped/another")
            && log.contains("dist-tag del nonexistent is not a dist-tag on @scoped/another"),
        "{log}"
    );
}
#[test]
fn subcommand_completion() {
    let d = tempfile::tempdir().unwrap();
    for (args, expected) in [
        (vec!["mod", "dist-tag"], "add\nrm\nls\n"),
        (vec!["mod", "dist-tag", "foobar"], ""),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(d.path())
            .args(["completion", "--"])
            .args(&args)
            .env("COMP_CWORD", args.len().to_string())
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
            expected
        );
    }
}

#[test]
fn missing_action_operands_return_the_command_reference_before_fetch() {
    let d = tempfile::tempdir().unwrap();
    let (out, err, requests) = invoke(d.path(), &["add", "--silent", "--json"], vec![], false);
    assert!(err.is_empty(), "{err}");
    assert!(requests.is_empty());
    let result: Value = serde_json::from_str(&out).unwrap();
    let error = &result["error"];
    assert_eq!(error["code"], "EUSAGE");
    assert_eq!(error["detail"], "");
    let summary = error["summary"].as_str().unwrap();
    assert!(
        summary.starts_with("must provide a spec with a name and version, and a tag to add\n\n")
    );
    assert!(summary.contains("\nUsage:\nmod dist-tag add "));
    assert!(summary.ends_with("Run \"mod help dist-tag\" for more info"));
}
