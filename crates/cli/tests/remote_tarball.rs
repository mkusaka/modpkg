//! Remote fixture tests for npm/cli install and Arborist's registry-resolved.js.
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

// npm/cli 7acc3775 workspaces/arborist/lib/add-rm-pkg-deps.js keeps
// optional URL requests in the public lock's compatibility section.
#[test]
fn optional_remote_add_and_inherited_request_keep_the_public_lock_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let data = archive(d);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/demo.tgz", server.local_addr().unwrap());
    let spec = format!("alias@{url}");
    let config = "registry=http://127.0.0.1:1/\nfetch-retries=0";
    fs::write(d.join(".npmrc"), config).unwrap();
    let worker = serve(server, "/demo.tgz", data);
    let add = ["install", "--allow-remote=root", "-O", spec.as_str()];
    run(d, &add, true);
    worker.join().unwrap();
    for inherited in [false, true] {
        if inherited {
            let args = ["install", "--allow-remote=root", "--offline", "alias"];
            run(d, &args, true);
        }
        let read = |file: &str| {
            let bytes = fs::read(d.join(file)).unwrap();
            serde_json::from_slice::<Value>(&bytes).unwrap()
        };
        let pkg = read("package.json");
        assert!(pkg.get("dependencies").is_none());
        assert_eq!(pkg["optionalDependencies"]["alias"], url);
        let lock = read("package-lock.json");
        let owner = &lock["packages"][""];
        assert_eq!(owner["optionalDependencies"]["alias"], url);
        assert_eq!(owner["dependencies"]["alias"], url);
        assert_eq!(lock["packages"]["node_modules/alias"]["name"], "demo");
    }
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

// The lock provides a version but no URL or integrity. The selected
// manifest must come from the alias target's scope, and its digest is still
// mandatory before any archive reaches the staged tree.
#[test]
fn version_only_alias_uses_the_scoped_manifest_and_verifies_the_archive() {
    for matches in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        let bytes = named_archive(d, "@org/demo");
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        fs::write(
            d.join(".npmrc"),
            format!(
                "registry=http://127.0.0.1:1/\n@org:registry=http://{addr}/org/\n\
                 replace-registry-host=always\nfetch-timeout=3000\nfetch-retries=0\n"
            ),
        )
        .unwrap();
        let root = json!({
            "name":"app","version":"1.0.0","dependencies":{"alias":"npm:@org/demo@^1"}
        });
        let lock = json!({"name":"app","version":"1.0.0","lockfileVersion":3,"packages":{
            "":root,"node_modules/alias":{"name":"@org/demo","version":"1.0.0"}
        }});
        fs::write(d.join("package.json"), root.to_string()).unwrap();
        fs::write(d.join("package-lock.json"), lock.to_string()).unwrap();
        let modules = d.join("node_modules");
        fs::create_dir(&modules).unwrap();
        fs::write(modules.join("old"), "previous").unwrap();
        let sri = from_data(if matches { &bytes } else { b"different" }, "sha512")
            .unwrap()
            .to_string();
        let metadata = json!({"name":"@org/demo","versions":{
            "1.0.0":{"name":"@org/demo","version":"1.0.0","dist":{
                "tarball":"http://127.0.0.1:1/@org/demo/-/demo-1.0.0.tgz","integrity":sri
            }}
        }});
        let worker = std::thread::spawn(move || {
            serve(
                server.try_clone().unwrap(),
                "/org/@org%2fdemo",
                metadata.to_string().into_bytes(),
            )
            .join()
            .unwrap();
            serve(server, "/org/@org/demo/-/demo-1.0.0.tgz", bytes)
                .join()
                .unwrap();
        });
        let stderr = run(d, &["ci"], matches);
        worker.join().unwrap();
        assert_eq!(
            fs::read_to_string(d.join("package-lock.json")).unwrap(),
            lock.to_string()
        );
        let package = modules.join("alias/package.json");
        if matches {
            let value: Value = serde_json::from_slice(&fs::read(package).unwrap()).unwrap();
            assert_eq!(value["name"], "@org/demo");
            assert_eq!(value["version"], "1.0.0");
        } else {
            assert!(stderr.contains("EINTEGRITY"), "{stderr}");
            assert_eq!(fs::read_to_string(modules.join("old")).unwrap(), "previous");
            assert!(!package.exists());
        }
    }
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

// npm/cli workspaces/arborist/test/arborist/reify.js:3642,3682,3722.
// Exercise the same three sources. The JS fixture stubs Git extraction and
// silently drops the malformed source. Native registry ingestion rejects
// both, so keep the policy checks separate from the successful install.
const ABBREV_111: &[u8] = include_bytes!("../../pacote/tests/fixtures/abbrev-1.1.1.tgz");
const ABBREV_PATH: &str = "/abbrev/-/abbrev-1.1.1.tgz";

#[test]
fn registry_host_modes_do_not_reinterpret_non_http_sources() {
    use modpkg_arborist::registry_resolved::registry_resolved;
    use modpkg_pacote::registry::from_packument;

    let registry = "http://127.0.0.1:12345/";
    let git = "git+ssh://git@github.com:a/b/c.git#lkjadflkjasdf";
    let custom = "git+ssh://git@customgit.com:a/b/c.git#lkjadflkjasdf";
    let invalid = "hey been trying to break this test";
    for mode in ["never", "npmjs", "always"] {
        for (name, raw, expected) in [
            ("gitssh", git, Some(git)),
            ("gitssh", custom, Some(custom)),
            ("notaurl", invalid, None),
        ] {
            assert_eq!(registry_resolved(raw, registry, mode).as_deref(), expected);
            let doc = json!({
                "name":name,"dist-tags":{"latest":"1.1.1"},"versions":{
                    "1.1.1":{"name":name,"version":"1.1.1","dist":{
                        "tarball":raw,"integrity":from_data(ABBREV_111,"sha512").unwrap().to_string()
                    }}
                }
            });
            let error = from_packument(&doc, name, "1.1.1", &Default::default()).unwrap_err();
            assert!(error.contains("no `dist.tarball` field"), "{error}");
            assert!(!error.contains(raw));
        }
    }
}

fn pinned_reify(mode: &str, corrupt: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let registry = TcpListener::bind("127.0.0.1:0").unwrap();
    let original = TcpListener::bind("127.0.0.1:0").unwrap();
    let mirror = format!("http://{}", registry.local_addr().unwrap());
    let origin = format!("http://{}", original.local_addr().unwrap());
    let (url, destination, unused, policy) = match mode {
        "never" => (
            format!("{origin}{ABBREV_PATH}"),
            original,
            registry,
            "--allow-remote=all",
        ),
        "npmjs" => (
            format!("https://registry.npmjs.org{ABBREV_PATH}"),
            registry,
            original,
            "--allow-remote=none",
        ),
        "always" => (
            format!("{origin}{ABBREV_PATH}"),
            registry,
            original,
            "--allow-remote=none",
        ),
        _ => unreachable!(),
    };
    fs::write(
        root.join(".npmrc"),
        format!("registry={mirror}/\nfetch-retries=0\nfetch-timeout=2000\n"),
    )
    .unwrap();
    let project = json!({"name":"myproject","version":"1.0.0","dependencies":{"abbrev":"1.1.1"}});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    let pin = from_data(ABBREV_111, "sha512").unwrap().to_string();
    let lock = json!({"name":"myproject","version":"1.0.0","lockfileVersion":3,"packages":{
        "":project,"node_modules/abbrev":{"version":"1.1.1","resolved":url,"integrity":pin}
    }})
    .to_string();
    let public = root.join("package-lock.json");
    fs::write(&public, &lock).unwrap();
    let mut data = ABBREV_111.to_vec();
    if corrupt {
        data[0] ^= 1;
    }
    let worker = serve(destination, ABBREV_PATH, data);
    let stderr = run(
        root,
        &[
            "ci",
            "--no-audit",
            "--ignore-scripts",
            "--replace-registry-host",
            mode,
            policy,
        ],
        !corrupt,
    );
    assert_eq!(fs::read_to_string(public).unwrap(), lock);
    let package = root.join("node_modules/abbrev/package.json");
    if corrupt {
        assert!(stderr.contains("EINTEGRITY"), "{stderr}");
        assert!(!package.exists());
    } else {
        let manifest: Value = serde_json::from_slice(&fs::read(package).unwrap()).unwrap();
        assert_eq!(manifest["name"], "abbrev");
        assert_eq!(manifest["version"], "1.1.1");
        let hidden: Value = serde_json::from_slice(
            &fs::read(root.join("node_modules/.package-lock.json")).unwrap(),
        )
        .unwrap();
        let entry = &hidden["packages"]["node_modules/abbrev"];
        assert_eq!(entry["integrity"], pin);
        assert_eq!(entry["resolved"], url);
    }
    worker.join().unwrap();
    unused.set_nonblocking(true).unwrap();
    assert_eq!(
        unused.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn registry_host_modes_preserve_lock_pins() {
    for mode in ["never", "npmjs", "always"] {
        pinned_reify(mode, false);
        pinned_reify(mode, true);
    }
}

// npm/cli workspaces/arborist/test/arborist/reify.js:3642,3682,3722.
// This exercises the ordinary registry portion from a fresh packument. The
// installer requires a digest even though the upstream mock omits it.
fn serve_abbrev(
    registry: TcpListener,
    archive: TcpListener,
    dist: Value,
) -> std::thread::JoinHandle<()> {
    let doc = json!({
        "name":"abbrev","dist-tags":{"latest":"1.1.1"},
        "versions":{"1.1.1":{"name":"abbrev","version":"1.1.1","dist":dist}}
    });
    std::thread::spawn(move || {
        serve(registry, "/abbrev", doc.to_string().into_bytes())
            .join()
            .unwrap();
        serve(archive, ABBREV_PATH, ABBREV_111.to_vec())
            .join()
            .unwrap();
    })
}

#[test]
fn fresh_host_replacement_preserves_source_through_offline_replay() {
    let pin = from_data(ABBREV_111, "sha512").unwrap().to_string();
    for mode in ["never", "npmjs", "always"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let registry = TcpListener::bind("127.0.0.1:0").unwrap();
        let mirror = registry.local_addr().unwrap();
        let origin = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = if mode == "npmjs" {
            format!("https://registry.npmjs.org{ABBREV_PATH}")
        } else {
            format!("http://{}{ABBREV_PATH}", origin.local_addr().unwrap())
        };
        let (archive, policy) = if mode == "never" {
            (origin, "--allow-remote=all")
        } else {
            (registry.try_clone().unwrap(), "--allow-remote=none")
        };
        let dist = json!({"tarball":url,"integrity":pin});
        let worker = serve_abbrev(registry, archive, dist);
        let project = r#"{"name":"myproject","version":"1.0.0","dependencies":{"abbrev":"1.1.1"}}"#;
        fs::write(root.join("package.json"), project).unwrap();
        let config = format!(
            "registry=http://{mirror}/\nreplace-registry-host={mode}\n\
             fetch-retries=0\nfetch-timeout=3000\n"
        );
        fs::write(root.join(".npmrc"), config).unwrap();
        let install = ["install", "--no-audit", "--ignore-scripts", policy];
        run(root, &install, true);
        worker.join().unwrap();

        let path = root.join("package-lock.json");
        let saved = fs::read(&path).unwrap();
        let public: Value = serde_json::from_slice(&saved).unwrap();
        let record = &public["packages"]["node_modules/abbrev"];
        assert_eq!(record["version"], "1.1.1");
        assert_eq!(record["resolved"], url);
        assert_eq!(record["integrity"], pin);
        let check = || {
            let bytes = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
            let hidden: Value = serde_json::from_slice(&bytes).unwrap();
            let entry = &hidden["packages"]["node_modules/abbrev"];
            assert_eq!(entry["resolved"], url);
            assert_eq!(entry["integrity"], pin);
            let file = root.join("node_modules/abbrev/package.json");
            let pkg: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
            assert_eq!(pkg["name"], "abbrev");
            assert_eq!(pkg["version"], "1.1.1");
        };
        check();
        fs::remove_dir_all(root.join("node_modules")).unwrap();
        let replay = ["ci", "--offline", "--no-audit", "--ignore-scripts", policy];
        run(root, &replay, true);
        check();
        assert_eq!(fs::read(&path).unwrap(), saved);
    }
}

#[test]
fn missing_digest_is_computed_only_by_the_standalone_registry_fetcher() {
    use modpkg_config::Config;
    use modpkg_pacote::registry::{RegistryFetcher, from_packument};
    use std::collections::BTreeMap;

    for (mode, host) in [
        ("npmjs", "registry.npmjs.org"),
        ("always", "registry.garbage.org"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let registry = TcpListener::bind("127.0.0.1:0").unwrap();
        let mirror = format!("http://{}/", registry.local_addr().unwrap());
        let settings = BTreeMap::from([
            ("cache".into(), root.join("cache").display().to_string()),
            ("registry".into(), mirror),
            ("replace-registry-host".into(), mode.into()),
            ("allow-remote".into(), "none".into()),
            ("fetch-retries".into(), "0".into()),
            ("fetch-timeout".into(), "3000".into()),
        ]);
        let config = Config::load_from(root, &BTreeMap::new(), &settings, None).unwrap();
        let url = format!("https://{host}{ABBREV_PATH}");
        let dest = tempfile::tempdir().unwrap();
        let archive = registry.try_clone().unwrap();
        let worker = serve_abbrev(registry, archive, json!({"tarball":url}));
        let mut fetch = RegistryFetcher::new(&config, "abbrev", "1.1.1", None).unwrap();
        let doc = fetch.packument().unwrap();
        let error = from_packument(doc, "abbrev", "1.1.1", &Default::default()).unwrap_err();
        assert!(error.contains("EINTEGRITY"), "{error}");
        assert!(fetch.manifest().unwrap().get("integrity").is_none());
        let result = fetch.extract(dest.path()).unwrap();
        worker.join().unwrap();
        assert_eq!(result["resolved"], url);
        let pin = from_data(ABBREV_111, "sha512").unwrap().to_string();
        assert_eq!(result["integrity"], pin);
        assert!(dest.path().join("package.json").is_file());
    }
}

// npm/cli workspaces/arborist/test/arborist/reify.js:3612,3642,3682,3722.
// Replay the original packuments unchanged over one registry. Inspect each
// input independently so rejecting an earlier required package cannot hide
// another one. Only a separate, pinned archive may enter extraction.
fn replay_host_metadata(mode: &str, custom: bool) {
    use modpkg_arborist::registry_resolved::registry_resolved;
    use modpkg_config::Config;
    use modpkg_pacote::registry::{RegistryFetcher, from_packument};
    use modpkg_pacote::remote::registry_tarball;
    use std::collections::BTreeMap;

    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let registry = TcpListener::bind("127.0.0.1:0").unwrap();
    let original = TcpListener::bind("127.0.0.1:0").unwrap();
    let mirror = format!("http://{}", registry.local_addr().unwrap());
    let origin = format!("http://{}", original.local_addr().unwrap());
    let settings = BTreeMap::from([
        ("cache".into(), root.join("cache").display().to_string()),
        ("registry".into(), format!("{mirror}/")),
        ("replace-registry-host".into(), mode.into()),
        ("allow-remote".into(), "none".into()),
        ("allow-git".into(), "none".into()),
        ("fetch-retries".into(), "0".into()),
        ("fetch-timeout".into(), "3000".into()),
    ]);
    let config = Config::load_from(root, &BTreeMap::new(), &settings, None).unwrap();
    let read = |name: &str, url: &str| {
        let doc = json!({
            "_id":name,"_rev":"lkjadflkjasdf","name":name,"dist-tags":{"latest":"1.1.1"},
            "versions":{"1.1.1":{"name":name,"version":"1.1.1","dist":{"tarball":url}}}
        });
        let worker = serve(
            registry.try_clone().unwrap(),
            &format!("/{name}"),
            doc.to_string().into_bytes(),
        );
        let mut fetcher = RegistryFetcher::new(&config, name, "1.1.1", None).unwrap();
        let received = fetcher.packument().unwrap();
        worker.join().unwrap();
        assert_eq!(received["versions"], doc["versions"]);
        let error = from_packument(received, name, "1.1.1", &Default::default()).unwrap_err();
        assert!(!error.contains(url));
        error
    };

    let git = if custom {
        "git+ssh://git@customgit.com:a/b/c.git#lkjadflkjasdf"
    } else {
        "git+ssh://git@github.com:a/b/c.git#lkjadflkjasdf"
    };
    assert!(read("gitssh", git).contains("dist.tarball"));
    assert_eq!(registry_resolved(git, &mirror, mode).as_deref(), Some(git));
    if custom {
        return;
    }
    let invalid = "hey been trying to break this test";
    assert!(read("notaurl", invalid).contains("dist.tarball"));
    assert_eq!(registry_resolved(invalid, &mirror, mode), None);
    let host = if mode == "always" {
        "registry.garbage.org"
    } else {
        "registry.npmjs.org"
    };
    let source = format!("https://{host}{ABBREV_PATH}");
    assert!(read("abbrev", &source).contains("EINTEGRITY"));
    let planned = registry_resolved(&source, &mirror, mode).unwrap();
    let (endpoint, listener) = if mode == "never" {
        assert_eq!(planned, source);
        (&origin, &original)
    } else {
        assert_eq!(planned, format!("{mirror}{ABBREV_PATH}"));
        (&mirror, &registry)
    };
    // Map the selected registry to a loopback listener before handing the
    // transport any URL. Never pass the external metadata URL to a client.
    let url = format!("{endpoint}{ABBREV_PATH}");
    let socket = listener.try_clone().unwrap();
    let worker = serve(socket, ABBREV_PATH, ABBREV_111.to_vec());
    let pin = from_data(ABBREV_111, "sha512").unwrap().to_string();
    let bytes = registry_tarball(&config, endpoint, &url, &pin).unwrap();
    worker.join().unwrap();
    assert_eq!(bytes, ABBREV_111);
    let dest = root.join("staging");
    fs::create_dir(&dest).unwrap();
    modpkg_pacote::extract(&bytes, &dest).unwrap();
    let manifest = fs::read(dest.join("package.json")).unwrap();
    let package: Value = serde_json::from_slice(&manifest).unwrap();
    assert_eq!(package["name"], "abbrev");
    assert_eq!(package["version"], "1.1.1");
    assert!(!root.join("node_modules").exists());
}

#[test]
fn custom_host_metadata_does_not_dispatch_git() {
    replay_host_metadata("npmjs", true);
}

#[test]
fn never_reads_original_packuments_on_loopback() {
    replay_host_metadata("never", false);
}

#[test]
fn npmjs_reads_original_packuments_on_loopback() {
    replay_host_metadata("npmjs", false);
}

#[test]
fn always_reads_original_packuments_on_loopback() {
    replay_host_metadata("always", false);
}

#[test]
fn cache_add_validates_direct_archives_before_recording_them() {
    use modpkg_cacache::entry_index::{HTTP_KEY, ls, read_entry};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let data = archive(root);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = server.local_addr().unwrap();
    let url = format!("http://{host}/sample.tgz");
    let cache = root.join("cache/_cacache");
    let key = format!("{HTTP_KEY}{url}");
    let denied = run(root, &["cache", "add", "--allow-remote=none", &url], false);
    assert!(denied.contains("EALLOWREMOTE"), "{denied}");
    assert!(!ls(&cache).unwrap().contains_key(&key));

    let args = ["cache", "add", "--allow-remote=root", &url];
    let invalid = serve(
        server.try_clone().unwrap(),
        "/sample.tgz",
        b"invalid".to_vec(),
    );
    run(root, &args, false);
    invalid.join().unwrap();
    assert!(!ls(&cache).unwrap().contains_key(&key));

    let worker = serve(server, "/sample.tgz", data.clone());
    run(root, &args, true);
    worker.join().unwrap();
    let entries = ls(&cache).unwrap();
    let item = &entries[&key];
    assert_eq!(item["size"], data.len());
    assert_eq!(read_entry(&cache, item).unwrap(), data);
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package-lock.json").exists());
}
