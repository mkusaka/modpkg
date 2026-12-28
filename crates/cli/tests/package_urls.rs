//! Cases from npm/cli test/lib/commands/{fund,repo,docs,bugs}.js.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
fn invoke(root: &Path, args: &[&str]) -> Output {
    invoke_mode(root, args, true)
}
fn invoke_mode(root: &Path, args: &[&str], json: bool) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    if json {
        cmd.arg("--json");
    }
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            cmd.env_remove(k);
        }
    }
    cmd.current_dir(root)
        .env("HOME", root)
        .env("PREFIX", root)
        .env("npm_config_cache", root.join("cache"))
        .args(args)
        .arg("--no-browser")
        .output()
        .unwrap()
}
fn ok(root: &Path, args: &[&str]) -> Value {
    let output = invoke(root, args);
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}
fn write(root: &Path, pkg: Value) {
    fs::create_dir_all(root).unwrap();
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
}
#[test]
fn package_links() {
    let temp = tempfile::tempdir().unwrap();
    let d = temp.path();
    write(
        d,
        json!({"name":"thispkg","version":"1.2.3","homepage":"https://example.com","repository":"https://example.com/thispkg.git","bugs":{"email":"bugs@example.com"}}),
    );
    assert_eq!(
        ok(d, &["repo", "--offline"])["url"],
        "https://example.com/thispkg"
    );
    assert_eq!(ok(d, &["home", "--offline"])["url"], "https://example.com");
    assert_eq!(
        ok(d, &["bugs", "--offline"])["url"],
        "mailto:bugs@example.com"
    );
    write(
        &d.join("child"),
        json!({"name":"child","repository":{"url":"git+ssh://git@github.com/foo/child.git","directory":"packages/a"}}),
    );
    assert_eq!(
        ok(d, &["repo", "./child", "--offline"])["url"],
        "https://github.com/foo/child/tree/HEAD/packages/a"
    );
    assert_eq!(
        ok(d, &["home", "./child", "--offline"])["url"],
        "https://github.com/foo/child#readme"
    );
    assert_eq!(
        ok(d, &["bugs", "./child", "--offline"])["url"],
        "https://github.com/foo/child/issues"
    );
    write(d, json!({"name":"norepo"}));
    assert_eq!(
        ok(d, &["bugs", "--offline"])["url"],
        "https://www.npmjs.com/package/norepo"
    );
    assert!(!invoke(d, &["repo", "--offline"]).status.success());
}
#[test]
fn funding() {
    let temp = tempfile::tempdir().unwrap();
    let d = temp.path();
    write(
        d,
        json!({"name":"root","version":"1.0.0","dependencies":{"a":"1","b":"1"}}),
    );
    write(
        &d.join("node_modules/a"),
        json!({"name":"a","version":"1.0.0","dependencies":{"b":"1","c":"1"}}),
    );
    write(
        &d.join("node_modules/b"),
        json!({"name":"b","version":"1.0.0","funding":["https://example.com/1",{"type":"x","url":"https://example.com/2"}]}),
    );
    write(
        &d.join("node_modules/c"),
        json!({"name":"c","version":"1.0.0","funding":"https://example.com/3","dependencies":{"a":"1"}}),
    );
    let report = ok(d, &["fund", "--offline"]);
    assert_eq!(report["length"], 2);
    assert_eq!(
        report["dependencies"]["b"]["funding"][0]["url"],
        "https://example.com/1"
    );
    assert_eq!(
        report["dependencies"]["c"]["funding"]["url"],
        "https://example.com/3"
    );
    assert_eq!(
        ok(d, &["fund", "b", "--which=2", "--offline"])["url"],
        "https://example.com/2"
    );
    for (arg, code) in [
        ("--which=0", "EFUNDNUMBER"),
        ("--global", "EFUNDGLOBAL"),
        ("a", "ENOFUND"),
    ] {
        let out = invoke(d, &["fund", arg, "--offline"]);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(code),
            "{out:?}"
        );
    }
}
#[test]
fn registry() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    let temp = tempfile::tempdir().unwrap();
    let d = temp.path();
    write(d, json!({"name":"root"}));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    fs::write(
        d.join(".npmrc"),
        format!(
            "registry=http://{}/\nfetch-timeout=2000",
            listener.local_addr().unwrap()
        ),
    )
    .unwrap();
    let worker = std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        let mut buffer = [0; 4096];
        let mut n = 0;
        while !buffer[..n].ends_with(b"\r\n\r\n") {
            let read = conn.read(&mut buffer[n..]).unwrap();
            assert!(read > 0);
            n += read;
        }
        assert!(buffer.starts_with(b"GET /example "));
        let data=json!({"name":"example","dist-tags":{"latest":"1.2.3"},"versions":{"1.2.3":{"name":"example","version":"1.2.3","repository":"github:team/example","funding":"https://example.com/fund"}}}).to_string();
        write!(
            conn,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",
            data.len()
        )
        .unwrap();
    });
    assert_eq!(
        ok(d, &["repo", "example"])["url"],
        "https://github.com/team/example"
    );
    worker.join().unwrap();
    assert_eq!(
        ok(d, &["fund", "example", "--offline"])["url"],
        "https://example.com/fund"
    );
}

#[test]
fn repo_workspaces() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let repo = "https://github.com/npm/workspaces-test";
    let a = "https://repo.workspace-a/";
    let b = "https://github.com/npm/workspace-b";
    let pkg = json!({
        "name":"workspaces-test","version":"1.2.3-test","repository":repo,
        "workspaces":["workspace-a","workspace-b","workspace-c"]
    });
    write(root, pkg);
    for (name, version, url) in [
        ("workspace-a", "1.2.3-a", "http://repo.workspace-a/"),
        ("workspace-b", "1.2.3-n", b),
    ] {
        let pkg = json!({"name":name,"version":version,"repository":url});
        write(&root.join(name), pkg);
    }
    let c = json!({"package.json":{"name":"workspace-n","version":"1.2.3-n"}});
    fs::write(root.join("workspace-c"), c.to_string()).unwrap();
    let check = |flags: &[&str], expected: &[&str]| {
        let mut args = vec!["repo", "--offline"];
        args.extend_from_slice(flags);
        let output = ok(root, &args);
        assert_eq!(output["url"].as_str(), expected.last().copied());
        let text = invoke_mode(root, &args, false);
        assert!(text.status.success(), "{text:?}");
        let stdout = String::from_utf8(text.stdout).unwrap();
        let urls: Vec<_> = stdout
            .lines()
            .filter(|s| s.starts_with("https://"))
            .collect();
        assert_eq!(urls, expected);
    };
    let flags = ["--workspaces", "--include-workspace-root"];
    check(&flags, &[repo, a, b]);
    check(&["--workspaces"], &[a, b]);
    check(&["--workspace=workspace-a"], &[a]);
    let bad = invoke(root, &["repo", "--offline", "--workspace=workspace-x"]);
    assert!(!bad.status.success());
    let error = String::from_utf8_lossy(&bad.stdout);
    let log = String::from_utf8_lossy(&bad.stderr);
    assert!(format!("{error}{log}").contains("workspace-x"));
    assert!(!error.contains("https://"));
    check(&["--workspace=workspace-x", "."], &[repo]);
}

#[test]
fn repo_urls() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let check = |name: &str, repository: Value, expected: &str| {
        write(&root.join(name), json!({"repository":repository}));
        let path = format!("./{name}");
        let result = ok(root, &["repo", "--offline", &path]);
        assert_eq!(result["url"], expected, "{name}");
    };
    for (prefix, host) in [("hosted", "github.com"), ("unhosted", "gothib.com")] {
        for (kind, scheme) in [
            ("git", "git://"),
            ("gitat", "git@"),
            ("ssh", "ssh://git@"),
            ("gitssh", "git+ssh://git@"),
            ("githttp", "git+http://"),
            ("githttps", "git+https://"),
        ] {
            if prefix == "unhosted" && kind == "gitat" {
                continue;
            }
            let sep = if kind == "gitat" { ':' } else { '/' };
            let http = prefix == "unhosted" && kind == "githttp";
            let proto = if http { "http" } else { "https" };
            for suffix in ["", "obj"] {
                let name = format!("{prefix}{kind}{suffix}");
                let raw = format!("{scheme}{host}{sep}foo/{name}");
                let repo = if suffix.is_empty() {
                    json!(raw)
                } else {
                    json!({"url":raw})
                };
                check(&name, repo, &format!("{proto}://{host}/foo/{name}"));
            }
        }
    }
    let directory = json!({
        "type":"git","url":"git+https://github.com/foo/test-repo-with-directory.git",
        "directory":"some/directory"
    });
    check(
        "directory",
        directory,
        "https://github.com/foo/test-repo-with-directory/tree/HEAD/some/directory",
    );
    let repo = "https://example.com/thispkg.git";
    let pkg = json!({"name":"thispkg","version":"1.2.3","repository":repo});
    write(root, pkg);
    let out = ok(root, &["repo", "--offline", "./."]);
    assert_eq!(out["url"], "https://example.com/thispkg");
}

#[test]
fn repo_missing_url() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let git = "git@gothib.com:foo/unhostedgitat";
    for (name, pkg) in [
        ("norepo", json!({"name":"norepo","version":"1.2.3"})),
        ("repoobbj-nourl", json!({"repository":{"no":"url"}})),
        ("unhostedgitat", json!({"repository":git})),
        ("unhostedgitatobj", json!({"repository":{"url":git}})),
    ] {
        write(&root.join(name), pkg);
        let path = format!("./{name}");
        let bad = invoke(root, &["repo", "--offline", &path]);
        assert!(!bad.status.success());
        let error = String::from_utf8_lossy(&bad.stdout);
        let log = String::from_utf8_lossy(&bad.stderr);
        assert!(format!("{error}{log}").contains(name), "{bad:?}");
    }
}

// npm/cli lib/package-url-cmd.js: explicit root manifests go through pacote.
#[test]
fn local_archive_urls_use_the_manifest_without_installing() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let archive = include_bytes!("../../pacote/tests/fixtures/abbrev-1.1.1.tgz");
    fs::write(root.join("local.tgz"), archive).unwrap();
    for (command, path, suffix) in [
        ("repo", "./local.tgz", ""),
        ("bugs", "file:local.tgz", "/issues"),
        ("docs", "./local.tgz", "#readme"),
    ] {
        let out = invoke(root, &[command, path, "--offline", "--allow-file=root"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap(),
            json!({
                "title":format!("abbrev {command} available at the following URL"),
                "url":format!("https://github.com/isaacs/abbrev-js{suffix}")
            })
        );
        if let Some(npm) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let expected = Command::new("node")
                .arg(npm)
                .current_dir(root)
                .env("HOME", root)
                .env("npm_config_cache", root.join("cache"))
                .args([
                    command,
                    path,
                    "--offline",
                    "--browser=false",
                    "--json",
                    "--allow-file=root",
                ])
                .output()
                .unwrap();
            assert!(expected.status.success(), "{expected:?}");
            assert_eq!(out.stdout, expected.stdout);
        }
    }
    let denied = invoke(
        root,
        &["docs", "./absent.tgz", "--offline", "--allow-file=none"],
    );
    assert!(!denied.status.success());
    assert!(
        String::from_utf8_lossy(&denied.stdout).contains("EALLOWFILE"),
        "{denied:?}"
    );
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package-lock.json").exists());
    assert_eq!(fs::read(root.join("local.tgz")).unwrap(), archive);
}

#[test]
fn later_missing_directory_preserves_previous_output_and_errno() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(
        root,
        json!({"name":"demo","version":"1.0.0","repository":"https://github.com/user/project"}),
    );
    for (cmd, suffix) in [("repo", ""), ("docs", "#readme"), ("bugs", "/issues")] {
        let out = invoke_mode(root, &[cmd, ".", "./absent", "--offline"], false);
        assert!(!out.status.success());
        #[cfg(unix)]
        assert_eq!(out.status.code(), Some(254), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
            format!(
                "demo {cmd} available at the following URL:\nhttps://github.com/user/project{suffix}\n"
            )
        );
        assert!(String::from_utf8_lossy(&out.stderr).contains("ENOENT"));
    }
}
