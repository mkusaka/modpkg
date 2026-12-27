//! A bare npm link can install a missing global dependency before linking it.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, ErrorKind, Write},
    net::TcpListener,
    path::Path,
    process::Command,
    thread,
    time::Duration,
};

const ABBREV: &[u8] = include_bytes!("../../pacote/tests/fixtures/abbrev-1.1.1.tgz");
const ARCHIVE: &str = "/abbrev/-/abbrev-1.1.1.tgz";
const PACKAGE: &str = r#"{"name":"app","version":"1.0.0","private":true}"#;
const LOCK: &str = r#"{"name":"app","version":"1.0.0","lockfileVersion":3,"packages":{"":{"name":"app","version":"1.0.0"}}}"#;

fn link(
    root: &Path,
    cache: &Path,
    listener: &TcpListener,
    specs: &[&str],
    offline: bool,
    error: Option<&str>,
) {
    let registry = format!("http://{}", listener.local_addr().unwrap());
    let integrity = modpkg_ssri::from_data(ABBREV, "sha512")
        .unwrap()
        .to_string();
    let metadata = json!({
        "name": "abbrev",
        "dist-tags": {"latest": "1.1.1", "stable": "1.1.1"},
        "versions": {"1.1.1": {
            "name": "abbrev", "version": "1.1.1",
            "dist": {"tarball": format!("{registry}{ARCHIVE}"), "integrity": integrity}
        }}
    })
    .to_string();
    let project = root.join("project");
    let prefix = root.join("prefix");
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
    cmd.current_dir(&project)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("PREFIX", root)
        .env("npm_config_registry", &registry)
        .env("npm_config_fetch_retries", "0")
        .env("npm_config_fetch_timeout", "5000")
        .arg("link")
        .args(specs)
        .arg("--prefix")
        .arg(&prefix)
        .args(["--registry", &registry, "--cache"])
        .arg(cache)
        .arg("--ignore-scripts");
    if offline {
        cmd.arg("--offline");
    }

    // Serve until the subprocess exits, including on cache misses. No blocking
    // accept remains when an offline invocation makes zero requests.
    listener.set_nonblocking(true).unwrap();
    let mut paths = Vec::new();
    let output = thread::scope(|scope| {
        let child = scope.spawn(move || cmd.output().unwrap());
        loop {
            let socket = match listener.accept() {
                Ok((socket, _)) => socket,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    if child.is_finished() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Err(e) => panic!("{e}"),
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut conn = BufReader::new(socket);
            let mut request = String::new();
            while !request.ends_with("\r\n\r\n") {
                assert_ne!(conn.read_line(&mut request).unwrap(), 0);
            }
            assert!(!request.to_ascii_lowercase().contains("authorization:"));
            let mut words = request.split_whitespace();
            assert_eq!(words.next(), Some("GET"));
            let path = words.next().unwrap();
            let body = match path {
                "/abbrev" => metadata.as_bytes(),
                ARCHIVE => ABBREV,
                _ => panic!("unexpected registry path {path}"),
            };
            paths.push(path.to_owned());
            write!(
                conn.get_mut(),
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            conn.get_mut().write_all(body).unwrap();
        }
        child.join().unwrap()
    });
    assert_eq!(
        output.status.success(),
        error.is_none(),
        "{specs:?}: {output:?}"
    );
    if offline {
        assert!(paths.is_empty(), "{paths:?}");
    } else {
        assert_eq!(paths, ["/abbrev", ARCHIVE]);
    }
    assert_eq!(
        fs::read(project.join("package.json")).unwrap(),
        PACKAGE.as_bytes()
    );
    assert_eq!(
        fs::read(project.join("package-lock.json")).unwrap(),
        LOCK.as_bytes()
    );
    let local = project.join("node_modules/abbrev");
    let global = prefix.join(if cfg!(windows) {
        "node_modules/abbrev"
    } else {
        "lib/node_modules/abbrev"
    });
    if let Some(code) = error {
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(code),
            "{specs:?}: {output:?}"
        );
        assert!(local.symlink_metadata().is_err());
        assert!(global.symlink_metadata().is_err());
    } else {
        assert!(global.is_dir() && !global.is_symlink());
        assert!(local.is_symlink());
        assert_eq!(
            local.canonicalize().unwrap(),
            global.canonicalize().unwrap()
        );
        let bytes = fs::read(local.join("package.json")).unwrap();
        let pkg: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(pkg["name"], "abbrev");
        assert_eq!(pkg["version"], "1.1.1");
        assert!(local.join("abbrev.js").is_file());
    }
}

fn project(root: &Path) {
    let app = root.join("project");
    fs::create_dir(&app).unwrap();
    fs::write(app.join("package.json"), PACKAGE).unwrap();
    fs::write(app.join("package-lock.json"), LOCK).unwrap();
}

#[test]
fn install_missing_global_then_link_and_repeat_offline() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let cache = root.join("cache");
    project(root);
    link(root, &cache, &listener, &["abbrev"], false, None);
    link(root, &cache, &listener, &["abbrev"], true, None);

    // Start again with only the warmed cache, without an existing link
    // or global install that could hide a missing metadata or archive entry.
    let replay = tempfile::tempdir().unwrap();
    project(replay.path());
    link(replay.path(), &cache, &listener, &["abbrev"], true, None);
}

#[test]
fn offline_missing_global_and_empty_cache_never_fetches() {
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    project(dir.path());
    let cache = dir.path().join("cache");
    link(
        dir.path(),
        &cache,
        &listener,
        &["abbrev"],
        true,
        Some("ENOTCACHED"),
    );
}

#[test]
fn qualified_link_resolves_missing_only_and_preserves_the_global() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let cache = root.join("cache");
    project(root);
    link(root, &cache, &listener, &["abbrev@1.1.1"], false, None);

    // npm/cli lib/commands/link.js missingArgsFromTree matches by name:
    // npm-package-arg exposes rawSpec, not a version field on its Result.
    let local = root.join("project/node_modules/abbrev");
    let marker = local.join("keep");
    fs::write(&marker, "original").unwrap();
    link(root, &cache, &listener, &["abbrev@2.0.0"], true, None);
    // No global resolution occurs here, even for distinct registry tags.
    link(
        root,
        &cache,
        &listener,
        &["abbrev@missing", "abbrev@stable"],
        true,
        None,
    );
    assert_eq!(fs::read_to_string(marker).unwrap(), "original");

    // Without the global, resolve the selector from the cached metadata.
    // Falling back to latest would erroneously install all three misses.
    for (spec, error) in [
        ("abbrev@^1.1.0", None),
        ("abbrev@stable", None),
        ("abbrev@2.0.0", Some("ETARGET")),
        ("abbrev@^2", Some("ETARGET")),
        ("abbrev@missing", Some("ETARGET")),
    ] {
        let fresh = tempfile::tempdir().unwrap();
        project(fresh.path());
        link(fresh.path(), &cache, &listener, &[spec], true, error);
    }
}

#[test]
fn repeated_registry_requests_install_once_before_linking() {
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let cache = dir.path().join("cache");
    project(dir.path());
    let exact = "abbrev@1.1.1";
    // The online case checks exactly one metadata and one archive request.
    link(dir.path(), &cache, &listener, &[exact, exact], false, None);

    for (specs, error) in [
        (["abbrev", exact], None),
        ([exact, "abbrev"], None),
        (["abbrev", "abbrev@2.0.0"], Some("ETARGET")),
        (["abbrev@2.0.0", "abbrev"], Some("ETARGET")),
        // npm/cli Arborist #add and add-rm-pkg-deps.js use the last
        // non-wildcard version or range, then a resolved tag, if any.
        (["abbrev@2.0.0", exact], None),
        ([exact, "abbrev@2.0.0"], Some("ETARGET")),
        (["abbrev@^2", exact], None),
        ([exact, "abbrev@^2"], Some("ETARGET")),
        (["abbrev@^2", "abbrev@*"], Some("ETARGET")),
        (["abbrev@stable", "abbrev@2.0.0"], None),
        (["abbrev@2.0.0", "abbrev@stable"], None),
        (["abbrev@stable", "abbrev@stable"], None),
        (["abbrev@missing", exact], Some("ETARGET")),
        ([exact, "abbrev@missing"], Some("ETARGET")),
        // Reject a network-order tie before creating any global package.
        (["abbrev@stable", "abbrev@latest"], Some("EUSAGE")),
    ] {
        let fresh = tempfile::tempdir().unwrap();
        project(fresh.path());
        link(fresh.path(), &cache, &listener, &specs, true, error);
    }
}
