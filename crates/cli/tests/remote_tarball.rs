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
fn serve(server: TcpListener, path: &str, data: Vec<u8>) -> std::thread::JoinHandle<()> {
    let path = path.to_owned();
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

fn lock_without_registry_url(d: &Path, integrity: &str) -> String {
    let root = json!({"name":"app","version":"1.0.0","dependencies":{"demo":"^1"}});
    fs::write(d.join("package.json"), root.to_string()).unwrap();
    let lock = json!({"name":"app","version":"1.0.0","lockfileVersion":3,"packages":{
        "":root,"node_modules/demo":{"version":"1.0.0","integrity":integrity}
    }})
    .to_string();
    fs::write(d.join("package-lock.json"), &lock).unwrap();
    lock
}

#[test]
fn omitted_registry_url_can_use_verified_content_without_packument() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let bytes = archive(d);
    let sri = from_data(&bytes, "sha512").unwrap().to_string();
    let lock = lock_without_registry_url(d, &sri);
    modpkg_cacache::write(
        &d.join("cache/_cacache"),
        &modpkg_ssri::Integrity::parse(&sri).unwrap(),
        &bytes,
    )
    .unwrap();
    run(d, &["ci", "--offline"], true);
    assert!(d.join("node_modules/demo/package.json").is_file());
    assert_eq!(
        fs::read_to_string(d.join("package-lock.json")).unwrap(),
        lock
    );
}

#[test]
fn omitted_registry_url_uses_the_lock_digest_for_the_exact_version() {
    for matches in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        let bytes = archive(d);
        // A registry can publish a different hash algorithm for the same bytes.
        // The lock remains authoritative even if the registry's hash matches.
        let sri = from_data(if matches { &bytes } else { b"other archive" }, "sha256")
            .unwrap()
            .to_string();
        let lock = lock_without_registry_url(d, &sri);
        fs::create_dir(d.join("node_modules")).unwrap();
        fs::write(d.join("node_modules/previous"), "old").unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let registry = format!("http://{}", server.local_addr().unwrap());
        fs::write(
            d.join(".npmrc"),
            format!("registry={registry}/\nfetch-timeout=3000\nfetch-retries=0"),
        )
        .unwrap();
        let dist = json!({"tarball":format!("{registry}/demo.tgz"),"integrity":from_data(&bytes,"sha512").unwrap().to_string()});
        let metadata = json!({"name":"demo","dist-tags":{"latest":"1.1.0"},"versions":{
            "1.0.0":{"name":"demo","version":"1.0.0","dist":dist},
            "1.1.0":{"name":"demo","version":"1.1.0"}
        }});
        let worker = std::thread::spawn(move || {
            serve(
                server.try_clone().unwrap(),
                "/demo",
                metadata.to_string().into_bytes(),
            )
            .join()
            .unwrap();
            serve(server, "/demo.tgz", bytes).join().unwrap();
        });
        let stderr = run(d, &["ci"], matches);
        worker.join().unwrap();
        assert_eq!(
            fs::read_to_string(d.join("package-lock.json")).unwrap(),
            lock
        );
        assert_eq!(d.join("node_modules/demo/package.json").exists(), matches);
        if !matches {
            assert!(stderr.contains("EINTEGRITY"), "{stderr}");
            assert_eq!(
                fs::read_to_string(d.join("node_modules/previous")).unwrap(),
                "old"
            );
        }
    }
}

// npm/cli test/lib/commands/install.js:481. No lockfile or warmed cache:
// both the packument and its tarball must be accepted by the registry path.
#[test]
fn registry_resolution_with_remote_disabled() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let bytes = named_archive(root, "abbrev");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}/npm/", listener.local_addr().unwrap());
    fs::write(
        root.join(".npmrc"),
        format!("registry={origin}\nfetch-retries=0\nfetch-timeout=3000\n"),
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        json!({"name":"@npmcli/test-package","version":"1.0.0","dependencies":{"abbrev":"^1.0.0"}})
            .to_string(),
    )
    .unwrap();
    let metadata = json!({"name":"abbrev","dist-tags":{"latest":"1.0.0"},"versions":{"1.0.0":{
        "name":"abbrev","version":"1.0.0","dist":{"tarball":format!("{origin}abbrev/-/abbrev-1.0.0.tgz"),"integrity":from_data(&bytes,"sha512").unwrap().to_string()}
    }}});
    let server = std::thread::spawn(move || {
        serve(
            listener.try_clone().unwrap(),
            "/npm/abbrev",
            metadata.to_string().into_bytes(),
        )
        .join()
        .unwrap();
        serve(listener, "/npm/abbrev/-/abbrev-1.0.0.tgz", bytes)
            .join()
            .unwrap();
    });
    run(
        root,
        &[
            "install",
            "--allow-remote=none",
            "--no-audit",
            "--ignore-scripts",
        ],
        true,
    );
    let installed: Value =
        serde_json::from_slice(&fs::read(root.join("node_modules/abbrev/package.json")).unwrap())
            .unwrap();
    assert_eq!(installed["name"], "abbrev");
    assert_eq!(installed["version"], "1.0.0");
    server.join().unwrap();
}

// npm/cli workspaces/arborist/test/arborist/reify.js. Verify the requests
// made by reify itself, including the distinction between compared and
// original URLs. All HTTP responses originate at disposable loopback ports.
enum Destination {
    Registry(&'static str),
    Original(&'static str),
    Denied,
}
fn reify_archive(base: &str, source: &str, selector: &str, expected: Destination, linked: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let bytes = named_archive(root, "abbrev");
    let mirror = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = format!("http://{}", mirror.local_addr().unwrap());
    let old = format!("http://{}", origin.local_addr().unwrap());
    let url = source.replace("$mirror", &host).replace("$origin", &old);
    let selector = selector.replace("$origin", &old);
    let registry = format!("{host}{base}");
    let pkg = json!({"name":"app","version":"1.0.0","dependencies":{"abbrev":"1.0.0"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join(".npmrc"),format!("registry={registry}\nreplace-registry-host={selector}\nfetch-timeout=3000\nfetch-retries=0\n")).unwrap();
    let dist = json!({"tarball":url,"integrity":from_data(&bytes,"sha512").unwrap().to_string()});
    let metadata = json!({"name":"abbrev","dist-tags":{"latest":"1.0.0"},"versions":{"1.0.0":{
        "name":"abbrev","version":"1.0.0","dist":dist
    }}})
    .to_string()
    .into_bytes();
    let permitted = !matches!(expected, Destination::Denied);
    let policy = if matches!(expected, Destination::Original(_)) {
        "--allow-remote=all"
    } else {
        "--allow-remote=none"
    };
    let route = format!("{}/abbrev", base.trim_end_matches('/'));
    let worker = std::thread::spawn(move || {
        serve(mirror.try_clone().unwrap(), &route, metadata)
            .join()
            .unwrap();
        match expected {
            Destination::Registry(path) => serve(mirror, path, bytes).join().unwrap(),
            Destination::Original(path) => serve(origin, path, bytes).join().unwrap(),
            Destination::Denied => {}
        }
    });
    let strategy = if linked {
        "--install-strategy=linked"
    } else {
        "--install-strategy=hoisted"
    };
    let err = run(
        root,
        &[
            "install",
            policy,
            strategy,
            "--no-audit",
            "--ignore-scripts",
        ],
        permitted,
    );
    worker.join().unwrap();
    if permitted {
        let installed = root.join("node_modules/abbrev");
        assert_eq!(installed.is_symlink(), linked);
        let pkg: Value =
            serde_json::from_slice(&fs::read(installed.join("package.json")).unwrap()).unwrap();
        assert_eq!(pkg["name"], "abbrev");
        assert_eq!(pkg["version"], "1.0.0");
    } else {
        assert!(err.contains("EALLOWREMOTE"), "{err}");
        assert!(!root.join("node_modules/abbrev").exists());
    }
}

#[test]
fn reify_registry_direct_url_in_linked_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let data = named_archive(root, "abbrev");
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/abbrev-1.0.0.tgz", socket.local_addr().unwrap());
    fs::write(
        root.join("package.json"),
        json!({"dependencies":{"abbrev":url}}).to_string(),
    )
    .unwrap();
    fs::write(
        root.join(".npmrc"),
        "registry=http://127.0.0.1:1/\nfetch-retries=0\n",
    )
    .unwrap();
    let server = serve(socket, "/abbrev-1.0.0.tgz", data);
    run(
        root,
        &[
            "install",
            "--allow-remote=root",
            "--install-strategy=linked",
            "--ignore-scripts",
            "--no-audit",
        ],
        true,
    );
    server.join().unwrap();
    let link = root.join("node_modules/abbrev");
    assert!(link.is_symlink() && link.join("package.json").exists());
}

#[test]
fn reify_registry_never() {
    reify_archive(
        "",
        "$origin/abbrev/-/abbrev-1.0.0.tgz",
        "never",
        Destination::Original("/abbrev/-/abbrev-1.0.0.tgz"),
        false,
    );
}

#[test]
fn reify_registry_npmjs() {
    reify_archive(
        "",
        "https://registry.npmjs.org/abbrev/-/abbrev-1.0.0.tgz",
        "npmjs",
        Destination::Registry("/abbrev/-/abbrev-1.0.0.tgz"),
        false,
    );
}

#[test]
fn reify_registry_always() {
    reify_archive(
        "",
        "$origin/abbrev/-/abbrev-1.0.0.tgz",
        "always",
        Destination::Registry("/abbrev/-/abbrev-1.0.0.tgz"),
        false,
    );
}

#[test]
fn reify_registry_same_prefix() {
    reify_archive(
        "/api/npm/npm-all",
        "$origin/api/npm/npm-all/abbrev/-/abbrev-1.0.0.tgz",
        "always",
        Destination::Registry("/api/npm/npm-all/abbrev/-/abbrev-1.0.0.tgz"),
        false,
    );
}

#[test]
fn reify_registry_prepend_path() {
    reify_archive(
        "/custom/deep/path/registry",
        "$origin/abbrev-1.0.0.tgz",
        "always",
        Destination::Registry("/custom/deep/path/registry/abbrev-1.0.0.tgz"),
        false,
    );
}

#[test]
fn reify_registry_name_prefix() {
    reify_archive(
        "/abb",
        "$origin/abbrev-1.0.0.tgz",
        "always",
        Destination::Registry("/abb/abbrev-1.0.0.tgz"),
        false,
    );
}

#[test]
fn reify_registry_replace_path() {
    reify_archive(
        "/npm/a",
        "$origin/npm/b/abbrev/-/abbrev-1.0.0.tgz",
        "$origin/npm/b",
        Destination::Registry("/npm/a/abbrev/-/abbrev-1.0.0.tgz"),
        false,
    );
}

#[test]
fn reify_registry_host_only() {
    reify_archive(
        "/",
        "$origin/abbrev/-/abbrev-1.0.0.tgz",
        "$origin/",
        Destination::Registry("/abbrev/-/abbrev-1.0.0.tgz"),
        false,
    );
}

#[test]
fn reify_registry_no_matching_path() {
    reify_archive(
        "/npm/a",
        "$origin/npm/b/abbrev/-/abbrev-1.0.0.tgz",
        "$origin/npm/c",
        Destination::Original("/npm/b/abbrev/-/abbrev-1.0.0.tgz"),
        false,
    );
}

#[test]
fn reify_registry_under_path() {
    reify_archive(
        "/npm",
        "$mirror/npm/abbrev/-/abbrev-1.0.0.tgz",
        "npmjs",
        Destination::Registry("/npm/abbrev/-/abbrev-1.0.0.tgz"),
        false,
    );
}

#[test]
fn reify_registry_outside_path() {
    reify_archive(
        "/npm/",
        "$mirror/other/abbrev/-/abbrev-1.0.0.tgz",
        "npmjs",
        Destination::Denied,
        false,
    );
}

#[test]
fn reify_registry_root_path() {
    reify_archive(
        "",
        "$mirror/other/abbrev-1.0.0.tgz",
        "npmjs",
        Destination::Registry("/other/abbrev-1.0.0.tgz"),
        false,
    );
}

#[test]
fn reify_registry_mirror() {
    reify_archive(
        "",
        "https://registry.npmjs.org/abbrev/-/abbrev-1.0.0.tgz",
        "npmjs",
        Destination::Registry("/abbrev/-/abbrev-1.0.0.tgz"),
        false,
    );
}

#[test]
fn reify_registry_mirror_always() {
    reify_archive(
        "/npm",
        "$origin/abbrev/-/abbrev-1.0.0.tgz",
        "always",
        Destination::Registry("/npm/abbrev/-/abbrev-1.0.0.tgz"),
        false,
    );
}

#[test]
fn reify_registry_linked() {
    reify_archive(
        "/npm",
        "$mirror/npm/abbrev/-/abbrev-1.0.0.tgz",
        "npmjs",
        Destination::Registry("/npm/abbrev/-/abbrev-1.0.0.tgz"),
        true,
    );
}

#[test]
fn reify_registry_swap_protocol() {
    reify_archive(
        "/custom/deep/path/registry",
        "https://127.0.0.1:1/abbrev-1.0.0.tgz",
        "always",
        Destination::Registry("/custom/deep/path/registry/abbrev-1.0.0.tgz"),
        false,
    );
}
