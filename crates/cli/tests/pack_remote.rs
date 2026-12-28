//! npm/cli pack.js and libnpmpack: anonymous loopback tarball sources.
use modpkg_libnpmpack::{Options, Package};
use std::{
    fs,
    io::{BufRead, BufReader, ErrorKind, Write},
    net::TcpListener,
    process::{Command, Output},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

fn archive() -> Vec<u8> {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("package.json"),
        r#"{"name":"@local/demo","version":"1.0.0","scripts":{"prepack":"exit 9","prepare":"exit 9","postpack":"exit 9"}}"#,
    ).unwrap();
    let options = Options {
        destination: tmp.path().into(),
        dry_run: true,
        ignore_scripts: true,
        foreground: false,
        workspace_prefix: None,
        global_ignore_file: None,
    };
    Package::load(tmp.path())
        .unwrap()
        .archive(&options, &[])
        .unwrap()
        .data
}

fn request(cmd: &mut Command, data: &[u8]) -> (Output, usize) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let url = format!("http://{}/pkg.tgz", server.local_addr().unwrap());
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let mut count = 0;
            while !done.load(Ordering::Acquire) {
                let (mut stream, _) = match server.accept() {
                    Ok(client) => client,
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(error) => panic!("{error}"),
                };
                // Winsock inherits the listener's nonblocking mode. Poll only
                // accept; the request line can arrive after the connection.
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut lines = BufReader::new(&stream).lines();
                assert_eq!(lines.next().unwrap().unwrap(), "GET /pkg.tgz HTTP/1.1");
                for line in lines {
                    let line = line.unwrap();
                    if line.is_empty() {
                        break;
                    }
                    assert!(!line.to_ascii_lowercase().starts_with("authorization:"));
                }
                count += 1;
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len()).unwrap();
                stream.write_all(data).unwrap();
            }
            count
        });
        let output = cmd.arg(url).output();
        done.store(true, Ordering::Release);
        (output.unwrap(), worker.join().unwrap())
    })
}

fn check(mut cmd: Command, native: bool, data: &[u8], args: &[&str], error: Option<&str>) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let home = dir.path().join("home");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&home).unwrap();
    cmd.current_dir(&root).env_clear();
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
    cmd.env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("npm_config_cache", home.join("cache"))
        .env("npm_config_userconfig", home.join(".npmrc"))
        .env("npm_config_registry", "http://localhost:9/")
        .args([
            "pack",
            "--json",
            "--fetch-retries=0",
            "--fetch-timeout=5000",
        ])
        .args(args);
    let (out, count) = request(&mut cmd, data);
    let path = root.join("local-demo-1.0.0.tgz");
    if let Some(code) = error {
        assert!(!out.status.success(), "{args:?}: {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(code)
                || String::from_utf8_lossy(&out.stdout).contains(code),
            "{args:?}: {out:?}"
        );
        assert!(!path.exists());
        // npm can load the root manifest before rejecting a non-root
        // tarball. Native preflight rejects this request before fetching.
        if native || !args.contains(&"--allow-remote=root") {
            assert_eq!(count, 0, "{args:?}");
        }
    } else {
        assert!(out.status.success(), "{args:?}: {out:?}");
        assert!(count > 0);
        if native {
            assert_eq!(count, 1);
        }
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            report["@local/demo"],
            modpkg_libnpmpack::inspect(data).unwrap()
        );
        if args.contains(&"--dry-run") {
            assert!(!path.exists());
        } else {
            assert_eq!(fs::read(path).unwrap(), data);
        }
    }
}

#[test]
fn pack_explicit_remote_verifies_archive_and_refuses_unapproved_fetches() {
    let bytes = archive();
    for (args, error) in [
        (&["--allow-remote=all"][..], None),
        (&["--allow-remote", "all", "--dry-run"], None),
        (&[], Some("EALLOWREMOTE")),
        (&["--allow-remote=none"], Some("EALLOWREMOTE")),
        (&["--allow-remote=root"], Some("EALLOWREMOTE")),
        (&["--allow-remote=all", "--offline"], Some("ENOTCACHED")),
        (
            &["--allow-remote=all", "--no-offline=false"],
            Some("ENOTCACHED"),
        ),
        (
            &["--allow-remote=all", "--no-offline", "false"],
            Some("ENOTCACHED"),
        ),
        (
            &["--allow-remote=all", "--no-offline", "--offline"],
            Some("ENOTCACHED"),
        ),
        (
            &[
                "--allow-remote=all",
                "--offline",
                "--no-offline",
                "--dry-run",
            ],
            None,
        ),
        (
            &[
                "--allow-remote=all",
                "--no-prefer-offline",
                "--no-prefer-online",
                "--dry-run",
            ],
            None,
        ),
    ] {
        check(
            Command::new(env!("CARGO_BIN_EXE_mod")),
            true,
            &bytes,
            args,
            error,
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            check(npm, false, &bytes, args, error);
        }
    }
}
