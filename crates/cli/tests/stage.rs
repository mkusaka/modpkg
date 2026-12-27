//! Adapted npm/cli tests for registry inspection. Loopback registry only.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Output},
    thread,
    time::{Duration, Instant},
};

const ID: &str = "11223344-5566-7788-99aa-bbccddeeff00";

fn execute(root: &Path, args: &[&str], responses: Vec<(String, Vec<u8>)>) -> Output {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    let registry = format!("http://{}/", socket.local_addr().unwrap());
    let handle = thread::spawn(move || {
        for (uri, response) in responses {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut stream = loop {
                if let Ok((stream, _)) = socket.accept() {
                    stream.set_nonblocking(false).unwrap();
                    break stream;
                }
                assert!(Instant::now() < deadline, "missing GET {uri}");
                thread::sleep(Duration::from_millis(5));
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut head = String::new();
            reader.read_line(&mut head).unwrap();
            assert_eq!(head, format!("GET {uri} HTTP/1.1\r\n"));
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                assert!(!line.to_ascii_lowercase().starts_with("authorization:"));
            }
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                response.len()
            )
            .unwrap();
            stream.write_all(&response).unwrap();
        }
    });
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .args(args)
        .args(["--registry", &registry, "--fetch-retries=0"])
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_userconfig", root.join("user.npmrc"))
        .output()
        .unwrap();
    handle.join().unwrap();
    result
}
fn body(v: Value) -> Vec<u8> {
    serde_json::to_vec(&v).unwrap()
}
fn ok(out: Output) -> String {
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn list_filter_and_pagination() {
    let dir = tempfile::tempdir().unwrap();
    let items = vec![json!({"id":ID,"packageName":"@app/one"}); 100];
    let responses = [items, vec![json!({"id":"last"})]]
        .into_iter()
        .enumerate()
        .map(|(i, page)| {
            (
                format!("/-/stage?page={i}&perPage=100&package=%40app%2Fone"),
                body(json!({"items":page,"total":101})),
            )
        })
        .collect();
    let out = ok(execute(
        dir.path(),
        &["stage", "list", "@app/one", "--json"],
        responses,
    ));
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v[100]["id"], "last");
}

#[test]
fn view_and_validate() {
    let dir = tempfile::tempdir().unwrap();
    let out = ok(execute(
        dir.path(),
        &["stage", "view", ID],
        vec![(
            format!("/-/stage/{ID}"),
            body(
                json!({"actor":"bot","actorType":"user","packageName":"foo","version":"1.0.0","tag":null}),
            ),
        )],
    ));
    assert_eq!(
        out,
        "package name: foo\nversion: 1.0.0\nstaged by: bot (user)\n"
    );
    for args in [
        vec!["stage", "view", "../parent"],
        vec!["stage", "list", "foo@1"],
        vec!["stage", "download", "bad-id"],
        vec!["stage", "approve", "not-a-stage"],
        vec!["trust", "revoke", "foo"],
    ] {
        assert!(!execute(dir.path(), &args, vec![]).status.success());
    }
}

#[test]
fn download_scoped_tarball_does_not_clobber() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        body(json!({"name":"@app/one","version":"1.2.3"})),
    )
    .unwrap();
    let package = modpkg_libnpmpack::Package::load(root).unwrap();
    let archive = package
        .archive(
            &modpkg_libnpmpack::Options {
                dry_run: true,
                destination: root.into(),
                ignore_scripts: true,
                foreground: false,
                workspace_prefix: None,
                global_ignore_file: None,
            },
            &[],
        )
        .unwrap();
    let get = |data: Vec<u8>| {
        execute(
            root,
            &["stage", "download", ID, "--json"],
            vec![(format!("/-/stage/{ID}/tarball"), data)],
        )
    };
    assert!(!get(b"invalid".to_vec()).status.success());
    let contents: Value = serde_json::from_str(&ok(get(archive.data.clone()))).unwrap();
    assert_eq!(contents["@app/one"], archive.contents);
    let filename = root.join(format!("app-one-1.2.3-{ID}.tgz"));
    assert_eq!(fs::read(&filename).unwrap(), archive.data);
    fs::write(&filename, "previous").unwrap();
    assert!(!get(archive.data).status.success());
    assert_eq!(fs::read(&filename).unwrap(), b"previous");
}

#[test]
fn trusted_publishers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), body(json!({"name":"@app/one"}))).unwrap();
    for (provider, claims, expected) in [
        (
            "github",
            json!({"repository":"owner/project","workflow_ref":{"file":"publish.yml"}}),
            json!({"repository":"owner/project","file":"publish.yml"}),
        ),
        (
            "gitlab",
            json!({"project_path":"owner/project","ci_config_ref_uri":{"file":"job.yml"}}),
            json!({"project":"owner/project","file":"job.yml"}),
        ),
        (
            "circleci",
            json!({"oidc.circleci.com/context-ids":["test"]}),
            json!({"contextIds":["test"]}),
        ),
    ] {
        let response = json!([{"type":provider,"claims":claims,"permissions":["createPackage","createStagedPackage"]}]);
        let output = ok(execute(
            root,
            &["trust", "list", "--json"],
            vec![("/-/package/@app%2fone/trust".into(), body(response))],
        ));
        let mut expected = expected;
        expected["type"] = json!(provider);
        expected["permissions"] = json!(["createPackage", "createStagedPackage"]);
        assert_eq!(serde_json::from_str::<Value>(&output).unwrap(), expected);
    }
}

#[test]
fn unpublish_previews_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        body(json!({"name":"one","version":"1.2.3"})),
    )
    .unwrap();
    for args in [
        vec!["unpublish", "one@1.2.3", "--force"],
        vec!["unpublish", "one", "--dry-run"],
        vec!["unpublish", "one@latest", "--dry-run"],
    ] {
        assert!(!execute(root, &args, vec![]).status.success());
    }
    let run = |args: &[&str], versions: Value| {
        execute(
            root,
            args,
            vec![("/one?write=true".into(), body(json!({"versions":versions})))],
        )
    };
    let args = ["unpublish", "--dry-run"];
    assert!(!run(&args, json!({})).status.success());
    assert!(!run(&args, json!({"1.2.3":{}})).status.success());
    assert_eq!(
        ok(run(&args, json!({"1.2.3":{},"1.2.4":{}}))),
        "- one@1.2.3\n"
    );
    assert_eq!(
        ok(run(
            &["unpublish", "--dry-run", "--force"],
            json!({"1.2.3":{}})
        )),
        "- one\n"
    );
}

const STAGE: &str = "1de6f3db-2ed9-4d72-b3dd-8f0e2b474a2f";
fn examples() -> Value {
    json!([{"id":STAGE,"packageName":"@npmcli/example-package","version":"1.2.3","tag":"latest","createdAt":"2026-03-16T09:00:00.000Z","actor":"octocat","actorType":"user","shasum":"4f7f5f1d5bcf2f72f6e4d6c4f3b2812d8a2f6c19","status":"validating"},
        {"id":"f8e7a45b-7a5f-4f31-8e6d-9dd1c6ef38c0","packageName":"example-lib","version":"0.4.0","tag":"next","createdAt":"2026-03-15T18:22:11.000Z","actor":"npm-bot","actorType":"trusted automation","shasum":"8eb3b4e9b6e3d0d2c86be1e6d4f43f4be62e80ad","status":"staged"}])
}
#[test]
fn list_upstream() {
    let dir = tempfile::tempdir().unwrap();
    let list = |args: &[&str], filter: &str, items: Value| {
        let total = items.as_array().unwrap().len();
        ok(execute(
            dir.path(),
            args,
            vec![(
                format!("/-/stage?page=0&perPage=100{filter}"),
                body(json!({"items":items,"page":0,"perPage":100,"total":total})),
            )],
        ))
    };
    let output = list(&["stage", "list"], "", examples());
    for label in [
        "package name: @npmcli/example-package",
        "package name: example-lib",
        "version: 1.2.3",
        "version: 0.4.0",
        "status: validating",
        "status: staged",
    ] {
        assert!(output.contains(label), "{output}");
    }
    assert_eq!(output.matches("status:").count(), 2);
    let filtered = list(
        &["stage", "list", "@npmcli/example-package"],
        "&package=%40npmcli%2Fexample-package",
        json!([examples()[0]]),
    );
    assert!(filtered.contains("@npmcli/example-package"));
    let json = list(&["stage", "list", "--json"], "", examples());
    assert_eq!(serde_json::from_str::<Value>(&json).unwrap(), examples());
    assert_eq!(
        list(&["stage", "list"], "", json!([])).trim(),
        "No staged packages found."
    );
    assert_eq!(
        list(
            &["stage", "list", "nonexistent"],
            "&package=nonexistent",
            json!([])
        )
        .trim(),
        "No staged versions of package name \"nonexistent\"."
    );
    let out = execute(dir.path(), &["stage", "list", "some-pkg@1.0.0"], vec![]);
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("EUSAGE"));
}
#[test]
fn next_page() {
    let dir = tempfile::tempdir().unwrap();
    let mut pages = Vec::new();
    let mut items = vec![];
    for i in 0..100 {
        let mut item = examples()[0].clone();
        item["id"] = format!("id-{i}").into();
        item["version"] = format!("1.0.{i}").into();
        items.push(item);
    }
    for (page, batch) in [json!(items), json!([examples()[1]])]
        .into_iter()
        .enumerate()
    {
        pages.push((
            format!("/-/stage?page={page}&perPage=100"),
            body(json!({"items":batch,"total":101,"perPage":100,"page":page})),
        ));
    }
    let out = ok(execute(dir.path(), &["stage", "list"], pages));
    assert!(out.contains("version: 1.0.0") && out.contains("version: 0.4.0"));
}
#[test]
fn view_upstream() {
    let dir = tempfile::tempdir().unwrap();
    let mut item = examples()[0].clone();
    item["status"] = "awaiting_approval".into();
    let run = |args: &[&str]| {
        ok(execute(
            dir.path(),
            args,
            vec![(format!("/-/stage/{STAGE}"), body(item.clone()))],
        ))
    };
    let out = run(&["stage", "view", STAGE]);
    for expected in [
        "id:",
        "package name: @npmcli/example-package",
        "version: 1.2.3",
        "status: awaiting_approval",
    ] {
        assert!(out.contains(expected), "{out}");
    }
    assert_eq!(
        serde_json::from_str::<Value>(&run(&["stage", "view", STAGE, "--json"])).unwrap(),
        item
    );
}
#[test]
fn require_stage_id() {
    let dir = tempfile::tempdir().unwrap();
    for cmd in ["view", "download", "approve", "reject"] {
        let out = execute(dir.path(), &["stage", cmd], vec![]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success()
                && err.contains("EUSAGE")
                && err.contains(&format!("npm stage {cmd} <stage-id>")),
            "{out:?}"
        );
        let out = execute(dir.path(), &["stage", cmd, "not-a-uuid"], vec![]);
        assert!(
            !out.status.success()
                && String::from_utf8_lossy(&out.stderr).contains("stage-id must be a valid UUID")
        );
    }
}
#[test]
fn empty_tarball() {
    let dir = tempfile::tempdir().unwrap();
    let out = execute(
        dir.path(),
        &["stage", "download", STAGE],
        vec![(format!("/-/stage/{STAGE}/tarball"), vec![0; 1024])],
    );
    assert!(
        !out.status.success()
            && String::from_utf8_lossy(&out.stderr)
                .contains("Could not read package.json from tarball")
    );
}

#[path = "support/registry.rs"]
mod registry;
#[test]
fn stage_responses() {
    let root = tempfile::tempdir().unwrap();
    for (action, method, suffix) in [
        ("approve", "POST", "/approve"),
        ("reject", "DELETE", ""),
        ("view", "GET", ""),
        ("download", "GET", "/tarball"),
    ] {
        for (status, reply) in [
            ("404 Not Found", json!({"error":"Not found"})),
            (
                "403 Forbidden",
                json!({"error":format!("You do not have permission to {action} this package")}),
            ),
            (
                "201 Created",
                json!({"message":"Package version approved and published successfully."}),
            ),
        ] {
            if status.starts_with("201") && method == "GET" {
                continue;
            }
            let socket = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/", socket.local_addr().unwrap());
            let worker = registry::serve(
                socket,
                vec![(
                    if method == "DELETE" && status.starts_with("201") {
                        "204 No Content"
                    } else {
                        status
                    },
                    reply,
                )],
            );
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root.path())
                .env("HOME", root.path())
                .env("USERPROFILE", root.path())
                .env("npm_config_userconfig", root.path().join("user.npmrc"))
                .args([
                    "stage",
                    action,
                    STAGE,
                    "--registry",
                    &url,
                    "--fetch-retries=0",
                ])
                .output()
                .unwrap();
            let calls = worker.join().unwrap();
            assert_eq!(calls[0].0, format!("{method} /-/stage/{STAGE}{suffix}"));
            let err = String::from_utf8_lossy(&out.stderr);
            if status.starts_with('4') {
                assert!(
                    !out.status.success() && err.contains(&status[..3]),
                    "{action}: {out:?}"
                );
            } else {
                if method == "DELETE" {
                    assert!(err.contains("permanently delete"), "{err}");
                }
                let text = ok(out);
                assert!(text.contains(if method == "DELETE" {
                    "has been rejected"
                } else {
                    "approved and published successfully"
                }));
            }
        }
    }
}

#[test]
fn stage_download() {
    for json_mode in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("package.json"),
            body(json!({"name":"@npmcli/test-package","version":"1.0.0"})),
        )
        .unwrap();
        if !json_mode {
            fs::write(root.join("index.js"), "module.exports = 42").unwrap();
        }
        let archive = modpkg_libnpmpack::Package::load(root)
            .unwrap()
            .archive(
                &modpkg_libnpmpack::Options {
                    dry_run: true,
                    destination: root.into(),
                    ignore_scripts: true,
                    foreground: false,
                    workspace_prefix: None,
                    global_ignore_file: None,
                },
                &[],
            )
            .unwrap();
        let mut args = vec!["stage", "download", STAGE];
        if json_mode {
            args.push("--json");
        }
        let out = ok(execute(
            root,
            &args,
            vec![(format!("/-/stage/{STAGE}/tarball"), archive.data.clone())],
        ));
        let filename = format!("npmcli-test-package-1.0.0-{STAGE}.tgz");
        assert_eq!(out.contains(&filename), !json_mode);
        assert_eq!(fs::read(root.join(filename)).unwrap(), archive.data);
    }
}
