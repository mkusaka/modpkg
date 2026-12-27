//! npm/cli test/lib/commands/diff.js, including its two project snapshots.
//! All package manifests and archives are generated locally.
use modpkg_libnpmpack::{Options, Package};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::Command,
    sync::mpsc,
    thread,
    time::Duration,
};

fn write(root: &Path, manifest: Value) {
    fs::create_dir_all(root).unwrap();
    fs::write(root.join("package.json"), format!("{manifest:#}\n")).unwrap();
}
fn package(root: &Path, name: &str, version: &str) {
    write(root, json!({"name":name,"version":version}));
    if name == "@npmcli/foo" && matches!(version, "0.1.0" | "1.0.0") {
        for key in ["a", "b"] {
            fs::write(
                root.join(format!("{key}.js")),
                format!("const {key} = \"{key}@{version}\"\n"),
            )
            .unwrap();
        }
        fs::write(
            root.join("index.js"),
            format!("const version = \"{version}\"\n"),
        )
        .unwrap();
    }
}
fn registry(url: &str, specs: &[&str]) -> HashMap<String, Vec<u8>> {
    let mut routes = HashMap::new();
    let mut packs = HashMap::new();
    for (i, spec) in specs.iter().enumerate() {
        let (name, version) = spec.rsplit_once('@').unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        package(root, name, version);
        let archive = Package::load(root)
            .unwrap()
            .archive(
                &Options {
                    dry_run: true,
                    destination: root.to_owned(),
                    ignore_scripts: true,
                    foreground: false,
                    workspace_prefix: None,
                    global_ignore_file: None,
                },
                &[],
            )
            .unwrap();
        let sri = modpkg_ssri::from_data(&archive.data, "sha512")
            .unwrap()
            .to_string();
        let path = format!("/tar-{i}.tgz");
        let pack = packs
            .entry(name)
            .or_insert_with(|| json!({"name":name,"dist-tags":{},"versions":{}}));
        pack["dist-tags"]["latest"] = version.into();
        pack["versions"][version] = json!({"name":name,"version":version,"dist":{"tarball":format!("{url}{path}"),"integrity":sri}});
        routes.insert(path, archive.data);
    }
    for (name, doc) in packs {
        routes.insert(
            format!("/{}", name.replace('/', "%2f")),
            doc.to_string().into_bytes(),
        );
    }
    routes
}
fn run(root: &Path, args: &[&str], specs: &[&str], ok: bool) -> String {
    let cache = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let routes = registry(&url, specs);
    let (tx, rx) = mpsc::channel();
    let h = thread::spawn(move || {
        while matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            let stream = match listener.accept() {
                Ok((socket, _)) => socket,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(2));
                    continue;
                }
                Err(e) => panic!("{e}"),
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut headers).unwrap() > 0);
            }
            assert!(!headers.to_ascii_lowercase().contains("authorization:"));
            assert!(headers.starts_with("GET "));
            let path = headers
                .split_whitespace()
                .nth(1)
                .unwrap()
                .replace("%2F", "%2f");
            let (status, body) = match routes.get(&path) {
                Some(bytes) => ("200 OK", bytes.as_slice()),
                None => ("404 Not Found", b"{}".as_slice()),
            };
            write!(
                reader.get_mut(),
                "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                body.len()
            )
            .unwrap();
            reader.get_mut().write_all(body).unwrap();
        }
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
    let output = cmd
        .current_dir(root)
        .env("HOME", cache.path())
        .env("USERPROFILE", cache.path())
        .env("NO_PROXY", "*")
        .args([
            "diff",
            "--registry",
            &url,
            "--fetch-retries=0",
            "--fetch-timeout=5000",
            "--cache",
        ])
        .arg(cache.path())
        .args(args)
        .output()
        .unwrap();
    let _ = tx.send(());
    h.join().unwrap();
    assert_eq!(output.status.success(), ok, "{args:?}: {output:?}");
    String::from_utf8(if ok { output.stdout } else { output.stderr }).unwrap()
}
fn versions(output: &str, a: &str, b: &str) {
    for (sign, value) in [("-", a), ("+", b)] {
        assert!(
            output
                .lines()
                .any(|line| line.strip_prefix(sign).is_some_and(|tail| tail
                    .trim()
                    .starts_with(&format!("\"version\": \"{value}\"")))),
            "{output}"
        );
    }
}
#[test]
fn assert_foo() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    package(root, "@npmcli/foo", "1.0.0");
    for args in [
        vec![],
        vec!["--diff=@npmcli/foo@0.1.0"],
        vec!["--diff=@npmcli/foo@~0.1.0"],
        vec!["--diff=0.1.0"],
        vec!["--diff=0.1.0", "./a.js", "./b.js"],
    ] {
        let out = run(root, &args, &["@npmcli/foo@0.1.0"], true);
        let expected = if args.len() > 1 {
            include_str!("fixtures/diff/filtered.patch")
        } else {
            include_str!("fixtures/diff/project.patch")
        };
        assert_eq!(
            out.trim(),
            expected.replace("\r\n", "\n").trim(),
            "{args:?}"
        );
    }
}
#[test]
fn missing_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for args in [
        vec![],
        vec!["--diff=@npmcli/foo@1.0.0"],
        vec!["--diff=0.1.0"],
        vec!["--diff=bar"],
    ] {
        assert!(
            run(root, &args, &[], false)
                .contains("Needs multiple arguments to compare or run from a project dir.")
        );
    }
    assert!(
        run(root, &["--diff=1.0.0", "--diff=2.0.0"], &[], false)
            .contains("Needs to be run from a project dir in order to diff two versions.")
    );
    assert!(
        run(
            root,
            &["--diff=git+https://github.com/user/foo"],
            &[],
            false
        )
        .contains("Spec type git not supported.")
    );
    fs::write(root.join("package.json"), "{invalid\"json").unwrap();
    assert!(
        run(root, &[], &[], false)
            .contains("Needs multiple arguments to compare or run from a project dir.")
    );
}
#[test]
fn absent_dependency() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(
        root,
        json!({"name":"my-project","version":"1.0.0","dependencies":{"bar":"^1.0.0"}}),
    );
    let out = run(root, &["--diff=bar@1.0.0"], &["bar@1.0.0"], true);
    assert!(
        out.contains("-  \"name\": \"bar\"") && out.contains("+  \"name\": \"my-project\""),
        "{out}"
    );
    let error = run(root, &["--diff=bar"], &[], false);
    assert!(
        error.contains("404 Not Found") && error.contains("bar"),
        "{error}"
    );
    write(root, json!({"version":"1.0.0"}));
    let out = run(root, &["--diff=bar"], &["bar@2.2.2"], true);
    assert!(out.contains("bar"));
    versions(&out, "2.2.2", "1.0.0");
    write(root, json!({"name":"@npmcli/foo","version":"1.0.0"}));
    let out = run(root, &["--diff=@npmcli/foo"], &["@npmcli/foo@2.2.2"], true);
    assert!(out.contains("@npmcli/foo"));
    versions(&out, "2.2.2", "1.0.0");
}
#[test]
fn installed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(
        root,
        json!({"name":"my-project","dependencies":{"bar":"^1.0.0"}}),
    );
    write(
        &root.join("node_modules/bar"),
        json!({"name":"bar","version":"1.0.0","dependencies":{"lorem":"^2.0.0"}}),
    );
    package(&root.join("node_modules/lorem"), "lorem", "2.0.0");
    for (spec, remote, a, b) in [
        ("bar", "bar@1.8.0", "1.0.0", "1.8.0"),
        ("bar@2.0.0", "bar@2.0.0", "1.0.0", "2.0.0"),
        ("lorem", "lorem@2.2.2", "2.0.0", "2.2.2"),
    ] {
        let out = run(
            root,
            &["--diff", spec],
            &[remote, "bar@3.0.0", "lorem@3.0.0"],
            true,
        );
        assert!(out.contains(spec.split('@').next().unwrap()));
        versions(&out, a, b);
    }
}
#[test]
fn global() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(
        root,
        json!({"name":"my-project","dependencies":{"lorem":"^3.0.0"}}),
    );
    package(&root.join("node_modules/lorem"), "lorem", "3.0.0");
    let prefix = root.join("global");
    package(
        &prefix.join(if cfg!(windows) {
            "node_modules/lorem"
        } else {
            "lib/node_modules/lorem"
        }),
        "lorem",
        "2.0.0",
    );
    let out = run(
        root,
        &[
            "--global",
            "--prefix",
            prefix.to_str().unwrap(),
            "--diff=lorem",
        ],
        &["lorem@1.0.0"],
        true,
    );
    assert!(out.contains("lorem"));
    versions(&out, "2.0.0", "1.0.0");
}

/// Both names include the version expected in the final patch. Supplying an
/// installed package does not also seed a registry entry for that version.
fn pair(
    args: [&str; 2],
    installed: &[&str],
    remote: &[&str],
    expected: [&str; 2],
    project: Option<&str>,
) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    if let Some(name) = project {
        let mut manifest = json!({"name":name,"dependencies":{}});
        for spec in installed {
            let (name, version) = spec.split_once('@').unwrap();
            manifest["dependencies"][name] = version.into();
            package(&root.join("node_modules").join(name), name, version);
        }
        write(root, manifest);
    }
    let out = run(root, &["--diff", args[0], "--diff", args[1]], remote, true);
    let [(src, a), (dst, b)] = expected.map(|s| s.split_once('@').unwrap());
    if src != dst {
        assert!(
            out.contains(&format!("-  \"name\": \"{src}\""))
                && out.contains(&format!("+  \"name\": \"{dst}\"")),
            "{args:?}: {out}"
        );
    } else {
        assert!(out.contains(src), "{out}");
    }
    if a != b {
        versions(&out, a, b);
    }
}
const ONE: &str = "bar@1.0.0";
const TWO: &str = "bar@2.0.0";
const FORK: &str = "bar-fork@1.0.0";
const PROJECT: Option<&str> = Some("my-project");
#[test]
fn qualified_first() {
    pair(
        [ONE, "bar@^2.0.0"],
        &[],
        &[ONE, "bar@2.2.2"],
        [ONE, "bar@2.2.2"],
        None,
    );
    pair([TWO, "bar"], &[ONE], &[TWO], [TWO, ONE], PROJECT);
    pair([ONE, "2.0.0"], &[], &[ONE, TWO], [ONE, TWO], None);
    pair(
        [ONE, "bar-fork"],
        &[],
        &[ONE, "bar-fork@2.0.0"],
        [ONE, "bar-fork@2.0.0"],
        None,
    );
}
#[test]
fn known_first() {
    pair(["bar", TWO], &[ONE], &[TWO], [ONE, TWO], PROJECT);
    pair(["bar", "bar-fork"], &[ONE, FORK], &[], [ONE, FORK], PROJECT);
    pair(["bar", "2.0.0"], &[ONE], &[TWO], [ONE, TWO], PROJECT);
    pair(["bar", "bar-fork"], &[ONE], &[FORK], [ONE, FORK], PROJECT);
}
#[test]
fn range_first() {
    pair(["1.0.0", TWO], &[], &[ONE, TWO], [ONE, TWO], None);
    pair(["1.0.0", "bar"], &[TWO], &[ONE], [ONE, TWO], PROJECT);
    pair(
        ["1.0.0", "2.0.0"],
        &[],
        &[ONE, TWO],
        [ONE, TWO],
        Some("bar"),
    );
    pair(["1.0.0", "bar"], &[], &[ONE, TWO], [ONE, TWO], None);
}
#[test]
fn unknown_first() {
    pair(
        ["bar", TWO],
        &[],
        &[TWO, "bar@3.0.0"],
        ["bar@3.0.0", TWO],
        None,
    );
    pair(
        ["bar-fork", "bar"],
        &[TWO],
        &["bar-fork@2.0.0"],
        ["bar-fork@2.0.0", TWO],
        PROJECT,
    );
    pair(
        ["bar", "^1.0.0"],
        &[],
        &["bar@1.5.0", TWO],
        [TWO, "bar@1.5.0"],
        None,
    );
    for project in [PROJECT, None] {
        pair(["bar", "bar-fork"], &[], &[ONE, FORK], [ONE, FORK], project);
    }
}
#[test]
fn missing_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    package(root, "lorem", "2.0.0");
    fs::write(root.join("node_modules"), "not a directory").unwrap();
    assert!(modpkg_arborist::Arborist::new(root).load_actual().is_err());
    let out = run(root, &["--diff=lorem"], &["lorem@2.2.2"], true);
    assert!(out.contains("lorem"));
    versions(&out, "2.2.2", "2.0.0");
    let out = run(
        root,
        &["--diff=1.0.0", "--diff=lorem@2.0.0"],
        &["lorem@1.0.0", "lorem@2.0.0"],
        true,
    );
    assert!(out.contains("lorem"));
    versions(&out, "1.0.0", "2.0.0");
}
#[test]
fn workspaces() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(
        root,
        json!({"name":"workspaces-test","version":"1.2.3","workspaces":["workspace-a","workspace-b","workspace-c"]}),
    );
    for id in ["a", "b", "c"] {
        let name = format!("workspace-{id}");
        package(&root.join(&name), &name, &format!("1.2.3-{id}"));
    }
    let specs = [
        "workspace-a@2.0.0-a",
        "workspace-b@2.0.0-b",
        "workspace-c@2.0.0-c",
    ];
    for (args, n) in [
        (vec!["--workspaces"], 3),
        (vec!["--workspace", "workspace-a"], 1),
    ] {
        let out = run(root, &args, &specs[..n], true);
        for (i, id) in ["a", "b", "c"].into_iter().enumerate() {
            assert_eq!(
                out.contains(&format!("\"name\": \"workspace-{id}\"")),
                i < n,
                "{out}"
            );
            if i < n {
                versions(&out, &format!("2.0.0-{id}"), &format!("1.2.3-{id}"));
            }
        }
    }
    let err = run(root, &["--workspace=workspace-x"], &[], false);
    assert!(
        err.contains("No workspaces found") && err.contains("workspace-x"),
        "{err}"
    );
}
