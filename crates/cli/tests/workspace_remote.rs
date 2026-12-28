//! Direct workspace URL dependencies count as root requests in npm Arborist.
use modpkg_ssri::from_data;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

fn run(root: &Path, args: &[&str], success: bool) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    cmd.current_dir(root).env_clear();
    for key in [
        "PATH",
        "SystemRoot",
        "COMSPEC",
        "PATHEXT",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let out = cmd
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_userconfig", root.join("user.npmrc"))
        .env("npm_config_cache", root.join("cache"))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
    String::from_utf8(out.stderr).unwrap()
}

fn read(path: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn serve(server: TcpListener, path: &str, data: Vec<u8>) -> std::thread::JoinHandle<()> {
    let path = path.to_owned();
    std::thread::spawn(move || {
        // A skipped second request must fail the fixture, not strand join().
        let limit = Duration::from_secs(10);
        let started = Instant::now();
        server.set_nonblocking(true).unwrap();
        let stream = loop {
            match server.accept() {
                Ok((stream, _)) => break stream,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(started.elapsed() < limit, "no request for {path}");
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("accepting {path}: {e}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(limit)).unwrap();
        stream.set_write_timeout(Some(limit)).unwrap();
        let mut socket = BufReader::new(stream);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(socket.read_line(&mut headers).unwrap(), 0);
        }
        assert!(headers.starts_with(&format!("GET {path} ")), "{headers}");
        assert!(!headers.to_ascii_lowercase().contains("authorization"));
        write!(
            socket.get_mut(),
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            data.len()
        )
        .unwrap();
        socket.get_mut().write_all(&data).unwrap();
    })
}

fn check_installed(root: &Path, url: &str, sri: &str) {
    let modules = root.join("node_modules");
    let hidden = read(modules.join(".package-lock.json"));
    let entry = &hidden["packages"]["node_modules/demo"];
    assert_eq!(entry["resolved"], url);
    assert_eq!(entry["integrity"], sri);
    assert_eq!(entry["version"], "1.0.0");
    assert_eq!(
        read(modules.join("demo/package.json")),
        json!({"name":"demo","version":"1.0.0"})
    );
    assert_eq!(
        fs::read(modules.join("demo/index.js")).unwrap().as_slice(),
        b"module.exports = 1\n"
    );
    assert_eq!(
        read(modules.join("member/package.json"))["dependencies"]["demo"],
        url
    );
}

#[test]
fn explicit_workspace_url_then_offline_ci() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("packages/member/package.json");
    let manifest = root.join("package.json");
    let lock = root.join("package-lock.json");
    fs::create_dir_all(member.parent().unwrap()).unwrap();
    fs::create_dir(root.join("source")).unwrap();
    fs::write(
        &manifest,
        r#"{"name":"app","version":"1.0.0","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::write(&member, r#"{"name":"member","version":"1.0.0"}"#).unwrap();
    fs::write(
        root.join("source/package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(root.join("source/index.js"), "module.exports = 1\n").unwrap();
    fs::write(
        root.join(".npmrc"),
        "registry=http://127.0.0.1:1/\nfetch-timeout=3000\nfetch-retries=0\nignore-scripts=true\naudit=false\nfund=false\n",
    ).unwrap();
    run(root, &["pack", "./source", "--offline"], true);
    let archive = root.join("demo-1.0.0.tgz");
    let data = fs::read(&archive).unwrap();
    let sri = from_data(&data, "sha512").unwrap().to_string();
    fs::remove_file(archive).unwrap();
    fs::remove_dir_all(root.join("source")).unwrap();

    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/demo.tgz", server.local_addr().unwrap());
    let install = ["install", "-w", "member", &url];
    assert!(run(root, &install, false).contains("EALLOWREMOTE"));
    assert!(read(&member).get("dependencies").is_none());
    assert!(!lock.exists());
    assert!(
        run(
            root,
            &["install", "-w", "member", "--allow-remote=root", &url],
            false
        )
        .contains("EALLOWREMOTE")
    );
    assert!(!lock.exists());
    let worker = serve(server, "/demo.tgz", data);
    run(
        root,
        &[
            "install",
            "-w",
            "member",
            "--allow-remote=root",
            &format!("demo@{url}"),
        ],
        true,
    );
    worker.join().unwrap();
    assert!(read(&manifest).get("dependencies").is_none());
    assert_eq!(read(&member)["dependencies"]["demo"], url);
    let bytes = fs::read(&lock).unwrap();
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    let packages = &doc["packages"];
    assert!(packages[""].get("dependencies").is_none());
    assert_eq!(packages["packages/member"]["dependencies"]["demo"], url);
    assert_eq!(packages["node_modules/demo"]["resolved"], url);
    assert_eq!(packages["node_modules/demo"]["integrity"], sri);
    check_installed(root, &url, &sri);

    fs::remove_dir_all(root.join("node_modules")).unwrap();
    assert!(run(root, &["ci", "--offline"], false).contains("EALLOWREMOTE"));
    assert!(!root.join("node_modules/demo").exists());
    run(root, &["ci", "--offline", "--allow-remote=root"], true);
    check_installed(root, &url, &sri);
    assert_eq!(fs::read(lock).unwrap(), bytes);
}
