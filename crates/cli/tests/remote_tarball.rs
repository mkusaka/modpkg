//! Remote fixture tests for npm/cli install and Arborist's registry-resolved.js.
use modpkg_ssri::from_data;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::Command,
};

fn run(d: &Path, args: &[&str], ok: bool) -> String {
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
    let out = cmd
        .current_dir(d)
        .env("HOME", d)
        .env("PREFIX", d)
        .env("npm_config_cache", d.join("cache"))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?}: {out:?}");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn archive(d: &Path) -> Vec<u8> {
    named_archive(d, "demo")
}
fn named_archive(d: &Path, name: &str) -> Vec<u8> {
    fs::create_dir(d.join("source")).unwrap();
    fs::write(
        d.join("source/package.json"),
        json!({"name":name,"version":"1.0.0"}).to_string(),
    )
    .unwrap();
    fs::write(
        d.join("package.json"),
        r#"{"name":"app","version":"1.0.0"}"#,
    )
    .unwrap();
    run(d, &["pack", "./source", "--offline"], true);
    let file = name.trim_start_matches('@').replace('/', "-");
    fs::read(d.join(format!("{file}-1.0.0.tgz"))).unwrap()
}
fn serve(server: TcpListener, path: &'static str, data: Vec<u8>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let (stream, _) = server.accept().unwrap();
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

#[test]
fn explicit_root_url_then_offline_ci() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let data = archive(d);
    let sri = from_data(&data, "sha512").unwrap().to_string();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = server.local_addr().unwrap();
    let url = format!("http://{host}/demo.tgz");
    fs::write(d.join(".npmrc"),format!("registry=http://127.0.0.1:1/\n//{host}/:_authToken=fixture\nfetch-timeout=3000\nfetch-retries=0")).unwrap();
    assert!(run(d, &["install", &url], false).contains("EALLOWREMOTE"));
    assert!(!d.join("package-lock.json").exists());
    let worker = serve(server, "/demo.tgz", data);
    run(d, &["install", "--allow-remote=root", &url], true);
    worker.join().unwrap();
    let lock = d.join("package-lock.json");
    let bytes = fs::read(&lock).unwrap();
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(doc["packages"][""]["dependencies"]["demo"], url);
    assert_eq!(doc["packages"]["node_modules/demo"]["resolved"], url);
    assert_eq!(doc["packages"]["node_modules/demo"]["integrity"], sri);
    fs::remove_dir_all(d.join("node_modules")).unwrap();
    assert!(run(d, &["ci", "--offline"], false).contains("EALLOWREMOTE"));
    run(d, &["ci", "--allow-remote=root", "--offline"], true);
    assert!(d.join("node_modules/demo/package.json").is_file());
    assert_eq!(fs::read(lock).unwrap(), bytes);
}

#[test]
fn registry_host_replacement_preserves_lock_and_checks_registry_path() {
    for (source, setting) in [
        ("https://registry.npmjs.org/demo.tgz", None),
        (
            "https://old.example/npm/private/demo.tgz",
            Some("https://old.example/npm/private"),
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        let data = archive(d);
        let sri = from_data(&data, "sha512").unwrap().to_string();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = server.local_addr().unwrap();
        let registry = format!("http://{host}/mirror/");
        fs::write(
            d.join(".npmrc"),
            format!("registry={registry}\nfetch-timeout=3000\nfetch-retries=0"),
        )
        .unwrap();
        let root = json!({"name":"app","version":"1.0.0","dependencies":{"demo":"^1"}});
        fs::write(d.join("package.json"), root.to_string()).unwrap();
        let mut doc = json!({"name":"app","version":"1.0.0","lockfileVersion":3,"packages":{"":root,"node_modules/demo":{"version":"1.0.0","integrity":sri,"resolved":source}}});
        let lock = d.join("package-lock.json");
        fs::write(&lock, doc.to_string()).unwrap();
        assert!(
            run(
                d,
                &["ci", "--replace-registry-host=never", "--offline"],
                false
            )
            .contains("EALLOWREMOTE")
        );
        let worker = serve(server, "/mirror/demo.tgz", data);
        let mut args = vec!["ci"];
        if let Some(prefix) = setting {
            args.extend(["--replace-registry-host", prefix]);
        }
        run(d, &args, true);
        worker.join().unwrap();
        assert_eq!(fs::read_to_string(&lock).unwrap(), doc.to_string());
        assert!(d.join("node_modules/demo/package.json").is_file());
        doc["packages"]["node_modules/demo"]["resolved"] =
            format!("http://{host}/mirror-elsewhere/demo.tgz").into();
        fs::write(&lock, doc.to_string()).unwrap();
        assert!(run(d, &["ci", "--offline"], false).contains("EALLOWREMOTE"));
        run(
            d,
            &["ci", "--offline", "--replace-registry-host=always"],
            true,
        );
    }
}

#[test]
fn alias_uses_the_registry_of_the_target_scope() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let data = named_archive(d, "@org/demo");
    let sri = from_data(&data, "sha512").unwrap().to_string();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = server.local_addr().unwrap();
    fs::write(d.join(".npmrc"),format!("registry=http://127.0.0.1:1/\n@org:registry=http://{host}/org/\nfetch-timeout=3000\nfetch-retries=0")).unwrap();
    let root = json!({"name":"app","version":"1.0.0","dependencies":{"alias":"npm:@org/demo@^1"}});
    fs::write(d.join("package.json"), root.to_string()).unwrap();
    let doc = json!({"name":"app","version":"1.0.0","lockfileVersion":3,"packages":{"":root,"node_modules/alias":{"name":"@org/demo","version":"1.0.0","integrity":sri,"resolved":"https://registry.npmjs.org/@org/demo/-/demo-1.0.0.tgz"}}});
    let lock = d.join("package-lock.json");
    fs::write(&lock, doc.to_string()).unwrap();
    let worker = serve(server, "/org/@org/demo/-/demo-1.0.0.tgz", data);
    run(d, &["ci"], true);
    worker.join().unwrap();
    assert_eq!(fs::read_to_string(lock).unwrap(), doc.to_string());
    assert!(d.join("node_modules/alias/package.json").is_file());
}
