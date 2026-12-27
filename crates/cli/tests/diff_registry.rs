//! Local registry exercise of the npm diff transport and cache policy.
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
fn explicit_registry_diff_and_offline_replay() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let run = |args: &[&str], success: bool| {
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
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("PREFIX", root)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.success(), success, "{args:?}: {output:?}");
        String::from_utf8(if success {
            output.stdout
        } else {
            output.stderr
        })
        .unwrap()
    };
    fs::create_dir(root.join("source")).unwrap();
    fs::write(
        root.join("source/package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(root.join("source/index.js"), "before\n").unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","version":"1.0.1"}"#,
    )
    .unwrap();
    fs::write(root.join("index.js"), "after\n").unwrap();
    run(&["pack", "./source", "--ignore-scripts", "--offline"], true);
    let bytes = fs::read(root.join("demo-1.0.0.tgz")).unwrap();
    let sri = from_data(&bytes, "sha512").unwrap().to_string();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let registry = format!("http://{}/repo/", listener.local_addr().unwrap());
    fs::write(root.join(".npmrc"),format!("registry={registry}\ncache=cache\nfetch-retries=0\nfetch-timeout=4000\nallow-remote=none\n")).unwrap();
    let pack=json!({"name":"demo","dist-tags":{"latest":"1.0.0"},"versions":{"1.0.0":{"name":"demo","version":"1.0.0","dist":{"tarball":format!("{registry}demo.tgz"),"integrity":sri}}}}).to_string();
    let server = std::thread::spawn(move || {
        for (path, body) in [
            ("/repo/demo", pack.as_bytes()),
            ("/repo/demo.tgz", bytes.as_slice()),
        ] {
            let (socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut conn = BufReader::new(socket);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(conn.read_line(&mut headers).unwrap() > 0);
            }
            assert!(headers.starts_with(&format!("GET {path} ")), "{headers}");
            assert!(!headers.to_ascii_lowercase().contains("authorization:"));
            write!(
                conn.get_mut(),
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                body.len()
            )
            .unwrap();
            conn.get_mut().write_all(body).unwrap();
        }
    });
    let patch = run(
        &[
            "diff",
            "--diff=demo@1.0.0",
            "--registry",
            &registry,
            "index.js",
        ],
        true,
    );
    assert!(patch.contains("-before\n+after"), "{patch}");
    server.join().unwrap();
    assert_eq!(
        run(
            &["diff", "--offline", "--diff=demo@latest", "index.js"],
            true
        ),
        patch
    );
    assert_eq!(
        run(
            &[
                "diff",
                "--offline",
                "--diff=alias@npm:demo@1.0.0",
                "index.js"
            ],
            true
        ),
        patch
    );
    assert!(run(&["diff", "--offline", "--diff=missing@1.0.0"], false).contains("ENOTCACHED"));
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package-lock.json").exists());
}
