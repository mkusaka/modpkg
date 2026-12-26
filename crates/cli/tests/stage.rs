//! Adapted npm/cli tests for registry inspection. Loopback GET requests only.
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
