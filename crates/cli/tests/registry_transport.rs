//! Registry network and cache behavior across install and ci.
use modpkg_ssri::from_data;
use serde_json::json;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    process::Command,
    time::Duration,
};

#[test]
fn reuse_install_connection_then_replay_verified_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let run = |args: &[&str], ok: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy()
                .to_ascii_lowercase()
                .starts_with("npm_config_")
            {
                cmd.env_remove(k);
            }
        }
        let out = cmd
            .current_dir(d)
            .env("HOME", d)
            .env("PREFIX", d)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.success(), ok, "{args:?} {out:?}");
        String::from_utf8_lossy(&out.stderr).into_owned()
    };

    fs::create_dir(d.join("source")).unwrap();
    fs::write(
        d.join("source/package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(
        d.join("package.json"),
        r#"{"name":"app","version":"1.0.0","dependencies":{"demo":"*"}}"#,
    )
    .unwrap();
    run(&["pack", "./source"], true);
    let archive = fs::read(d.join("demo-1.0.0.tgz")).unwrap();
    let sri = from_data(&archive, "sha512").unwrap().to_string();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let registry = format!("http://{}", server.local_addr().unwrap());
    fs::write(d.join(".npmrc"),format!("registry={registry}/\ncache=cache\nfetch-retries=0\nfetch-timeout=4000\n//other.invalid/:_authToken=fake\n")).unwrap();
    let data=json!({"name":"demo","dist-tags":{"latest":"1.0.0"},"versions":{"1.0.0":{"name":"demo","version":"1.0.0","dist":{"tarball":format!("{registry}/demo.tgz"),"integrity":sri}}}}).to_string();
    let worker = std::thread::spawn(move || {
        // Only one accept. The metadata and tarball must use one HTTP connection.
        let (socket, _) = server.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut conn = BufReader::new(socket);
        for (path, bytes) in [
            ("/demo", data.as_bytes()),
            ("/demo.tgz", archive.as_slice()),
        ] {
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(conn.read_line(&mut headers).unwrap() > 0);
            }
            assert!(headers.starts_with(&format!("GET {path} ")), "{headers}");
            assert!(!headers.to_ascii_lowercase().contains("authorization:"));
            write!(
                conn.get_mut(),
                "HTTP/1.1 200 OK\r\nConnection: keep-alive\r\nContent-Length: {}\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            conn.get_mut().write_all(bytes).unwrap();
        }
    });
    run(
        &[
            "install",
            "--fetch-retries",
            "0",
            "--fetch-timeout=4000",
            "--fetch-retry-factor",
            "2",
        ],
        true,
    );
    worker.join().unwrap();
    let lock = d.join("package-lock.json");
    let expected = fs::read(&lock).unwrap();
    run(&["ci", "--offline", "--prefer-online"], true);
    assert_eq!(fs::read(&lock).unwrap(), expected);
    assert!(d.join("node_modules/demo/package.json").is_file());
    fs::remove_file(&lock).unwrap();
    fs::remove_dir_all(d.join("node_modules")).unwrap();
    run(&["install", "--prefer-offline"], true);
    fs::remove_file(&lock).unwrap();
    fs::remove_dir_all(d.join("node_modules")).unwrap();
    run(&["install", "--cache-min=9999"], true);
}
