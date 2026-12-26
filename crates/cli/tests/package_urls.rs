//! Cases from npm/cli test/lib/commands/{fund,repo,docs,bugs}.js.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
fn invoke(root: &Path, args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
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
        .args(["--json", "--no-browser"])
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
