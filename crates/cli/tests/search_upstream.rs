//! npm/cli test/lib/commands/search.js. fixtures/search.json contains the pinned
//! test/fixtures/libnpmsearch-stream-result.js and deduplicated tap snapshots.
#[path = "support/registry.rs"]
mod registry;
use serde_json::{Value, json};
use std::{net::TcpListener, process::Command};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/search.json")).unwrap()
}
fn invoke(args: &[&str], packages: &Value) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/", listener.local_addr().unwrap());
    let replies = if args.is_empty() {
        vec![]
    } else {
        let objects = packages
            .as_array()
            .unwrap()
            .iter()
            .map(|p| json!({"package":p}))
            .collect::<Vec<_>>();
        vec![("200 OK", json!({"objects":objects}))]
    };
    let server = registry::serve(listener, replies);
    let tmp = tempfile::tempdir().unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(tmp.path())
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .env("NO_PROXY", "*")
        .args([
            "search",
            "--registry",
            &endpoint,
            "--no-color",
            "--fetch-retries=0",
        ])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(o.status.success(), !args.is_empty(), "{args:?} {o:?}");
    let req = server.join().unwrap();
    if !args.is_empty() {
        assert!(req[0].0.starts_with("GET /-/v1/search?text="));
    }
    String::from_utf8(if args.is_empty() { o.stderr } else { o.stdout })
        .unwrap()
        .replace("\r\n", "\n")
}
fn snapshot(args: &[&str], packages: &Value, key: &str) {
    let expected = fixture()["expected"][key].as_str().unwrap().to_owned();
    let mut text = String::new();
    for line in expected.split('\n') {
        text.push_str(line);
        text.push('\n');
        // The mock's joinedOutput removes the extra newline added to each text record by npm's output stream.
        if line.contains("https://npm.im/") {
            text.push('\n')
        }
    }
    assert_eq!(invoke(args, packages), text, "{key}");
}
#[test]
fn no_arguments() {
    assert!(invoke(&[], &json!([])).contains("search must be called with arguments"));
}
#[test]
fn text_results() {
    let data = fixture();
    snapshot(&["libnpm"], &data["packages"], "<name> text");
    snapshot(&["libnpm", "publish"], &data["packages"], "<name> text");
}
#[test]
fn parseable() {
    snapshot(
        &["libnpm", "--parseable"],
        &fixture()["packages"],
        "<name> --parseable",
    );
}
#[test]
fn colors() {
    let data = fixture();
    for (terms, key) in [
        (vec!["libnpm", "--color=always"], "<name> --color"),
        (
            vec!["libnpm", "publish", "--color=always"],
            "multiple terms --color",
        ),
        (vec!["/libnpm/", "--color=always"], "/<name>/--color"),
    ] {
        snapshot(&terms, &data["packages"], key);
    }
}
#[test]
fn json_results() {
    let data = fixture();
    let packages = &data["packages"];
    let out = invoke(&["libnpm", "--json"], packages);
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), *packages);
    let mut expected = packages.clone();
    expected
        .as_array_mut()
        .unwrap()
        .retain(|p| p["name"] != "\x1b[31mlibnpmversion\x1b[39m");
    let out = invoke(
        &["libnpm", "--json", "--searchexclude=libnpmversion"],
        packages,
    );
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), expected);
}
#[test]
fn missing_metadata() {
    let mut packages = json!([]);
    for name in ["foo", "custom-registry", "libnpmversion"] {
        let mut p = json!({"name":name,"version":"1.0.0","scope":"unscoped","description":"","keywords":[],"date":null,"author":{"name":"Foo","email":"foo@npmjs.com"},"maintainers":[{"username":"foo","email":"foo@npmjs.com"}]});
        if name != "custom-registry" {
            p["publisher"] = p["maintainers"][0].clone()
        }
        packages.as_array_mut().unwrap().push(p);
    }
    snapshot(&["foo"], &packages, "<name>");
    packages.as_array_mut().unwrap().remove(0);
    snapshot(&["custom"], &packages, "no publisher");
}
#[test]
fn empty_results() {
    snapshot(&["foo"], &json!([]), "empty search results");
    assert_eq!(invoke(&["foo", "--json"], &json!([])), "\n[]\n\n");
}
#[test]
fn exclusions() {
    let data = fixture();
    for pattern in ["libnpmversion", "/version/", "/version"] {
        snapshot(
            &["libnpm", "--searchexclude", pattern],
            &data["packages"],
            "exclude forward slash",
        );
    }
    snapshot(
        &["libnpm", "--searchexclude", "NLF"],
        &data["packages"],
        "exclude username with upper case letters",
    );
}

#[test]
fn registry_failure_preserves_status_without_response_body() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/", listener.local_addr().unwrap());
    let body = json!({"error":"ERR private registry detail"});
    let server = registry::serve(listener, vec![("500 Internal Server Error", body)]);
    let tmp = tempfile::tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(tmp.path())
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .env("NO_PROXY", "*")
        .args([
            "search",
            "foo",
            "--registry",
            &endpoint,
            "--fetch-retries=0",
        ])
        .output()
        .unwrap();
    assert!(!result.status.success(), "{result:?}");
    let requests = server.join().unwrap();
    assert!(requests[0].0.starts_with("GET /-/v1/search?text=foo&"));
    let diagnostic = String::from_utf8(result.stderr).unwrap();
    assert!(diagnostic.contains("E500"), "{diagnostic}");
    assert!(!diagnostic.contains("private registry detail"));
    assert!(result.stdout.is_empty());
}

#[test]
fn description_flags_are_consumed_without_changing_the_projection() {
    // npm 12.2.3 still includes descriptions in its parseable stream.
    let packages = &fixture()["packages"];
    for flag in ["--description", "--no-description", "--desc"] {
        for value in ["true", "false"] {
            snapshot(
                &["libnpm", flag, value, "--parseable"],
                packages,
                "<name> --parseable",
            );
        }
    }
}
