//! RemoteFetcher cases adapted from pacote/test/remote.js, served only on loopback.
use flate2::{Compression, write::GzEncoder};
use modpkg_config::Config;
use modpkg_npm_package_arg::resolve;
use modpkg_pacote::remote::{manifest, matches_origin, tarball};
use serde_json::json;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::TcpListener,
    path::Path,
};

// npm/cli 7acc3775 workspaces/arborist/test/registry-resolved.js,
// "rewrites a full replaceRegistryHost URL including its path".
#[test]
fn registry_path_removes_only_one_trailing_slash() {
    use modpkg_pacote::remote::registry_resolved;

    let src = "https://source.invalid/npm/pkg.tgz";
    let nested = "https://source.invalid/npm//pkg.tgz";
    let selector = "https://source.invalid/npm//";
    let mirror = "https://mirror.invalid/new/";
    assert_eq!(
        registry_resolved(src, mirror, selector).as_deref(),
        Some(src)
    );
    assert_eq!(
        registry_resolved(nested, mirror, selector).as_deref(),
        Some("https://mirror.invalid/new/pkg.tgz")
    );
    let path = "https://source.invalid/npm";
    for replace in ["https://source.invalid/npm/", path] {
        assert_eq!(
            registry_resolved(src, "https://mirror.invalid/new//", replace).as_deref(),
            Some("https://mirror.invalid/new//pkg.tgz")
        );
    }
}

fn config(d: &Path, url: &str, allow: &str, offline: bool) -> Config {
    let env = BTreeMap::from([
        ("HOME".into(), d.display().to_string()),
        ("PREFIX".into(), d.display().to_string()),
    ]);
    let opts = BTreeMap::from([
        ("allow-remote".into(), allow.into()),
        ("cache".into(), d.join("cache").display().to_string()),
        ("offline".into(), offline.to_string()),
        ("fetch-retries".into(), "0".into()),
        ("fetch-timeout".into(), "2000".into()),
        (
            format!("//{}/:_authToken", url.split('/').nth(2).unwrap()),
            "fixture-secret".into(),
        ),
    ]);
    Config::load_from(d, &env, &opts, None).unwrap()
}

fn serve(data: Vec<u8>, status: &'static str) -> (String, std::thread::JoinHandle<String>) {
    serve_path("/example.tgz", data, status)
}

fn serve_path(
    path: &'static str,
    data: Vec<u8>,
    status: &'static str,
) -> (String, std::thread::JoinHandle<String>) {
    serve_response(path, data, status, "")
}

fn serve_response(
    path: &'static str,
    data: Vec<u8>,
    status: &'static str,
    encoding: &'static str,
) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}{path}", listener.local_addr().unwrap());
    let join = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0; 4096];
        let mut n = 0;
        while !buffer[..n].ends_with(b"\r\n\r\n") {
            let count = stream.read(&mut buffer[n..]).unwrap();
            assert_ne!(count, 0);
            n += count;
        }
        let request = String::from_utf8_lossy(&buffer[..n]).to_ascii_lowercase();
        assert!(request.starts_with(&format!("get {path} ")));
        assert!(!request.contains("authorization") && !request.contains("fixture-secret"));
        let content_type = if path == "/404" {
            "application/json"
        } else {
            "application/octet-stream"
        };
        write!(
            stream,
            "HTTP/1.1 {status}\r\nCache-Control: max-age=432000\r\n\
             Accept-Ranges: bytes\r\nETag: \"a2177e7d2ad8d263e6c38e6fe8dd6f79\"\r\n\
             Last-Modified: Sat, 26 May 2018 16:03:07 GMT\r\nVary: Accept-Encoding\r\n\
             {encoding}Content-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            data.len()
        )
        .unwrap();
        stream.write_all(&data).unwrap();
        request
    });
    (url, join)
}

#[test]
fn resolves_and_verifies_integrity() {
    let d = tempfile::tempdir().unwrap();
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    let pkg=json!({"name":"example","version":"1.2.3","integrity":"fake","resolved":"fake","link":true}).to_string();
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o644);
    header.set_size(pkg.len() as u64);
    tar.append_data(&mut header, "package/package.json", pkg.as_bytes())
        .unwrap();
    let data = tar.into_inner().unwrap().finish().unwrap();
    let (url, join) = serve(data.clone(), "200 OK");
    let spec = resolve(Some("example"), &url, d.path()).unwrap();
    let cfg = config(d.path(), &url, "root", false);
    let doc = manifest(&cfg, &spec).unwrap();
    join.join().unwrap();
    assert_eq!(doc["name"], "example");
    assert_eq!(doc["version"], "1.2.3");
    assert_eq!(doc["resolved"], url);
    assert!(doc.get("link").is_none());
    assert!(matches_origin(&spec, &url));
    assert!(!matches_origin(&spec, &url.replace("example", "other")));
    let sri = doc["integrity"].as_str().unwrap();
    assert!(sri.starts_with("sha512-"));
    let offline = config(d.path(), &url, "root", true);
    assert_eq!(tarball(&offline, &url, sri).unwrap(), data);
    assert!(
        tarball(&offline, &url, "")
            .unwrap_err()
            .to_string()
            .contains("EINTEGRITY")
    );
    assert!(
        tarball(&config(d.path(), &url, "none", true), &url, sri)
            .unwrap_err()
            .to_string()
            .contains("EALLOWREMOTE")
    );
    let (url, join) = serve(b"corrupted".to_vec(), "200 OK");
    let wrong = modpkg_ssri::from_data(b"expected", "sha512")
        .unwrap()
        .to_string();
    assert!(
        tarball(&cfg, &url, &wrong)
            .unwrap_err()
            .to_string()
            .contains("EINTEGRITY")
    );
    join.join().unwrap();
}

#[test]
fn explicit_origin_and_no_redirects() {
    let d = tempfile::tempdir().unwrap();
    for url in [
        "http://registry.example.invalid/package.tgz",
        "https://user:pass@example.invalid/pkg.tgz",
        "https://example.invalid/pkg.tgz?secret=value",
        "https://example.invalid/pkg.tgz#fragment",
    ] {
        let spec = resolve(Some("example"), url, d.path()).unwrap();
        assert!(!matches_origin(&spec, url));
    }
    let (url, join) = serve(Vec::new(), "302 Found\r\nLocation: /different.tgz");
    let spec = resolve(Some("example"), &url, d.path()).unwrap();
    assert!(
        manifest(&Config::default(), &spec)
            .unwrap_err()
            .contains("EALLOWREMOTE")
    );
    let cfg = config(d.path(), &url, "all", false);
    assert!(manifest(&cfg, &spec).unwrap_err().contains("redirect"));
    join.join().unwrap();
}

#[test]
fn registry_tarball_requires_origin_and_directory_before_cache_lookup() {
    let tmp = tempfile::tempdir().unwrap();
    let registry = "https://mirror.example/repo/";
    let cfg = config(tmp.path(), registry, "root", true);
    for bad in [
        "https://mirror.example/repo",
        "https://mirror.example/repo-other/a.tgz",
        "https://mirror.example/repo/../a.tgz",
        "https://mirror.example:8443/repo/a.tgz",
        "http://mirror.example/repo/a.tgz",
    ] {
        let err = modpkg_pacote::remote::registry_tarball(&cfg, registry, bad, "").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{bad}");
    }
}

const ABBREV: &[u8] = include_bytes!("fixtures/abbrev-1.1.1.tgz");

fn deflated_archive() -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(ABBREV).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn http_compression_is_removed_before_verifying_and_caching_tarballs() {
    let pin = modpkg_ssri::from_data(ABBREV, "sha512")
        .unwrap()
        .to_string();
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    gzip.write_all(ABBREV).unwrap();
    for (header, wire) in [
        ("Content-Encoding: deflate\r\n", deflated_archive()),
        ("Content-Encoding: gzip\r\n", gzip.finish().unwrap()),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (url, worker) = serve_response("/abbrev.tgz", wire.clone(), "200 OK", header);
        let cfg = config(tmp.path(), &url, "root", false);
        assert_eq!(tarball(&cfg, &url, &pin).unwrap(), ABBREV);
        let request = worker.join().unwrap();
        assert!(request.contains("\r\naccept-encoding: gzip,deflate\r\n"));
        let offline = config(tmp.path(), &url, "root", true);
        assert_eq!(tarball(&offline, &url, &pin).unwrap(), ABBREV);

        let (url, worker) = serve_response("/abbrev.tgz", wire, "200 OK", header);
        assert_eq!(
            modpkg_npm_registry_fetch::get_remote(&url, &cfg).unwrap(),
            ABBREV
        );
        worker.join().unwrap();
    }
}

#[test]
fn http_deflate_rejects_wrong_pin_or_incomplete_transport_before_publish() {
    let wire = deflated_archive();
    let actual = modpkg_ssri::from_data(ABBREV, "sha512")
        .unwrap()
        .to_string();
    let wrong = modpkg_ssri::from_data(&wire, "sha512").unwrap().to_string();
    let mut truncated = wire.clone();
    truncated.pop();
    let mut trailing = wire.clone();
    trailing.push(0);
    for (data, pin) in [(wire, &wrong), (truncated, &actual), (trailing, &actual)] {
        let tmp = tempfile::tempdir().unwrap();
        let header = "Content-Encoding: deflate\r\n";
        let (url, worker) = serve_response("/abbrev.tgz", data, "200 OK", header);
        let cfg = config(tmp.path(), &url, "root", false);
        let err = tarball(&cfg, &url, pin).unwrap_err();
        worker.join().unwrap();
        if pin == &wrong {
            assert!(err.to_string().contains("EINTEGRITY"), "{err}");
        }
        let offline = config(tmp.path(), &url, "root", true);
        for digest in [&actual, &wrong] {
            let err = tarball(&offline, &url, digest).unwrap_err();
            assert_eq!(err.to_string(), "ENOTCACHED");
        }
    }
}

#[test]
fn bad_integrity() {
    let d = tempfile::tempdir().unwrap();
    let (url, server) = serve(ABBREV.to_vec(), "200 OK");
    let cfg = config(d.path(), &url, "root", false);
    let pin = "sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==";
    let err = modpkg_pacote::remote::extract(&cfg, &url, Some(pin), d.path()).unwrap_err();
    server.join().unwrap();
    assert!(err.to_string().starts_with("EINTEGRITY"), "{err}");
    let detail = err
        .get_ref()
        .unwrap()
        .downcast_ref::<modpkg_pacote::remote::IntegrityError>()
        .unwrap();
    assert_eq!(detail.expected.to_string(), pin);
    assert!(!d.path().join("package.json").exists());
}

#[test]
fn known_integrity() {
    let d = tempfile::tempdir().unwrap();
    let (url, server) = serve(ABBREV.to_vec(), "200 OK");
    let cfg = config(d.path(), &url, "root", false);
    let pin = modpkg_ssri::from_data(ABBREV, "sha512")
        .unwrap()
        .to_string();
    let got = modpkg_pacote::remote::extract(&cfg, &url, Some(&pin), d.path()).unwrap();
    server.join().unwrap();
    assert_eq!(got.to_string(), pin);
    assert!(d.path().join("abbrev.js").is_file());
}

// npm/pacote v22.0.1 test/remote.js "known integrity" and "packument".
// A pinned response reports the algorithm used for the remote read.
#[test]
fn pinned_remote_metadata_can_be_reused_under_the_reported_digest() {
    use modpkg_pacote::remote::RemoteFetcher;
    for algorithm in ["sha1", "sha256", "sha384", "sha512"] {
        let dir = tempfile::tempdir().unwrap();
        let (url, server) = serve(ABBREV.to_vec(), "200 OK");
        let cfg = config(dir.path(), &url, "root", false);
        let spec = resolve(None, &url, dir.path()).unwrap();
        let pin = modpkg_ssri::from_data(ABBREV, algorithm)
            .unwrap()
            .to_string();
        let mut source = RemoteFetcher::new(&cfg, &spec).with_integrity(&pin);
        let pack = source.packument("latest").unwrap();
        server.join().unwrap();
        let version = &pack["versions"]["1.1.1"];
        assert_eq!(version["_integrity"], pin);
        assert_eq!(version["dist"]["integrity"], pin);
        let digest = version["_integrity"].as_str().unwrap();
        let offline = config(dir.path(), &url, "root", true);
        let mut again = RemoteFetcher::new(&offline, &spec).with_integrity(digest);
        assert_eq!(again.packument("latest").unwrap(), pack);
    }
}

// Extend pacote/test/remote.js known-integrity extraction to raw V7
// packages. The URL suffix alone must not decide the compression format.
#[test]
fn remote_v7_with_and_without_a_pin() {
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_old();
    let body = br#"{"name":"sample","version":"1.0.0"}"#;
    header.set_size(body.len() as u64);
    header.set_mode(0o644);
    archive
        .append_data(&mut header, "package/package.json", &body[..])
        .unwrap();
    let data = archive.into_inner().unwrap();
    let pin = modpkg_ssri::from_data(&data, "sha512").unwrap().to_string();
    for expected in [None, Some(pin.as_str())] {
        let d = tempfile::tempdir().unwrap();
        let (url, server) = serve(data.clone(), "200 OK");
        let cfg = config(d.path(), &url, "root", false);
        let got = modpkg_pacote::remote::extract(&cfg, &url, expected, d.path()).unwrap();
        server.join().unwrap();
        assert_eq!(got.to_string(), pin);
        let file = d.path().join("package.json");
        assert_eq!(std::fs::read(file).unwrap(), body);
    }
}

// npm/pacote v22.0.1 test/fetcher.js "extract". A remote tarball uses
// the same ignore rules whether or not an independent digest is supplied.
#[test]
fn remote_git_ignore_option_keeps_the_download_digest() {
    use modpkg_pacote::remote::extract_with_git_ignore;
    use std::fs;

    for both in [false, true] {
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        let mut header = tar::Header::new_ustar();
        header.set_size(3);
        header.set_mode(0o644);
        tar.append_data(&mut header, "package/.gitignore", &b"git"[..])
            .unwrap();
        if both {
            tar.append_data(&mut header, "package/.npmignore", &b"npm"[..])
                .unwrap();
        }
        let bytes = tar.into_inner().unwrap().finish().unwrap();
        let sri = modpkg_ssri::from_data(&bytes, "sha512")
            .unwrap()
            .to_string();
        for allow in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let dest = root.path().join("pkg");
            fs::create_dir(&dest).unwrap();
            let (url, server) = serve(bytes.clone(), "200 OK");
            let cfg = config(root.path(), &url, "root", false);
            let pin = both.then_some(sri.as_str());
            let digest = extract_with_git_ignore(&cfg, &url, pin, &dest, allow).unwrap();
            server.join().unwrap();
            assert_eq!(digest.to_string(), sri);
            let git = dest.join(".gitignore");
            let npm = dest.join(".npmignore");
            assert_eq!(git.exists(), allow);
            if allow {
                assert_eq!(fs::read(git).unwrap(), b"git");
            }
            if both || !allow {
                let expected = if both { b"npm" } else { b"git" };
                assert_eq!(fs::read(npm).unwrap(), expected);
            } else {
                assert!(!npm.exists());
            }
        }
    }
}

#[test]
fn missing_tarball() {
    let d = tempfile::tempdir().unwrap();
    let body = json!({"error":"not found"});
    let (url, server) = serve_path("/404", body.to_string().into_bytes(), "404 Not Found");
    let cfg = config(d.path(), &url, "root", false);
    let err = modpkg_pacote::remote::extract(&cfg, &url, None, d.path()).unwrap_err();
    server.join().unwrap();
    let http = err
        .get_ref()
        .unwrap()
        .downcast_ref::<modpkg_npm_registry_fetch::errors::HttpError>()
        .unwrap();
    assert_eq!(http.status.as_u16(), 404);
    assert_eq!(http.code, "E404");
    assert_eq!(http.json().unwrap(), body);
    assert_eq!(http.package.as_ref(), Some(&url));
}

#[test]
fn not_a_tarball() {
    let d = tempfile::tempdir().unwrap();
    let mut body = b"this is lovely data but not a tarball".to_vec();
    body.resize(body.len() + 2048, 0);
    let (url, server) = serve_path("/not-tgz", body, "200 OK");
    let cfg = config(d.path(), &url, "root", false);
    let err = modpkg_pacote::remote::extract(&cfg, &url, None, d.path()).unwrap_err();
    server.join().unwrap();
    assert_eq!(
        err.to_string(),
        "TAR_BAD_ARCHIVE: Unrecognized archive format"
    );
}

// npm/pacote v22.0.1 test/remote.js "not a tarball", with a valid gzip
// envelope. npm/cli 7acc3775 node-tar parse.js includes padding in the
// byte count for a short body.
#[test]
fn remote_gzip_reports_the_decoded_tar_failure() {
    let mut header = tar::Header::new_ustar();
    header.set_path("package/item").unwrap();
    header.set_size(1025);
    header.set_mode(0o644);
    header.set_cksum();
    let mut short = header.as_bytes().to_vec();
    short.extend([0; 16]);
    let unknown = "TAR_BAD_ARCHIVE: Unrecognized archive format";
    let truncated = "TAR_BAD_ARCHIVE: Truncated input (needed 1536 more bytes, only 16 available)";
    for (raw, message) in [
        (b"not a package".to_vec(), unknown),
        (vec![0; 1024], unknown),
        (short, truncated),
    ] {
        let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
        gzip.write_all(&raw).unwrap();
        let d = tempfile::tempdir().unwrap();
        let (url, server) = serve(gzip.finish().unwrap(), "200 OK");
        let cfg = config(d.path(), &url, "root", false);
        let err = modpkg_pacote::remote::extract(&cfg, &url, None, d.path()).unwrap_err();
        server.join().unwrap();
        assert_eq!(err.to_string(), message);
    }
}

#[test]
fn fetch_timeout() {
    let d = tempfile::tempdir().unwrap();
    // Keep the listening socket open without ever returning a response.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/timeout", listener.local_addr().unwrap());
    let cfg = Config::load_from(
        d.path(),
        &BTreeMap::new(),
        &BTreeMap::from([
            ("allow-remote".into(), "root".into()),
            ("fetch-timeout".into(), "80".into()),
            ("fetch-retries".into(), "0".into()),
        ]),
        None,
    )
    .unwrap();
    let err = modpkg_pacote::remote::extract(&cfg, &url, None, d.path()).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
    assert!(err.to_string().starts_with("ERR_SOCKET_TIMEOUT"));
    assert!(err.to_string().contains("timeout"));
}

#[test]
fn replace_registry_host_always() {
    for host in ["registry.npmjs.org", "registry.somethingelse.org"] {
        let d = tempfile::tempdir().unwrap();
        let (url, server) = serve(ABBREV.to_vec(), "200 OK");
        let registry = url.strip_suffix("example.tgz").unwrap();
        let cfg = Config::load_from(
            d.path(),
            &BTreeMap::new(),
            &BTreeMap::from([
                ("registry".into(), registry.into()),
                ("cache".into(), d.path().join("cache").display().to_string()),
                ("replace-registry-host".into(), "always".into()),
            ]),
            None,
        )
        .unwrap();
        let pin = modpkg_ssri::from_data(ABBREV, "sha512")
            .unwrap()
            .to_string();
        assert_eq!(cfg.get("replace-registry-host"), Some("always"));
        let got = modpkg_pacote::remote::registry_archive(
            &cfg,
            registry,
            &format!("https://{host}/example.tgz"),
            &pin,
        )
        .unwrap();
        assert_eq!(got, ABBREV);
        server.join().unwrap();
    }
}

#[test]
fn packument_is_built_from_one_anonymous_archive() {
    use modpkg_pacote::remote::RemoteFetcher;
    let temp = tempfile::tempdir().unwrap();
    let (url, server) = serve(ABBREV.to_vec(), "200 OK");
    let cfg = config(temp.path(), &url, "root", false);
    let spec = resolve(Some("abbrev"), &url, temp.path()).unwrap();
    let mut source = RemoteFetcher::new(&cfg, &spec);
    let first = source.packument("latest").unwrap();
    server.join().unwrap();
    assert_eq!(first["name"], "abbrev");
    assert_eq!(first["dist-tags"]["latest"], "1.1.1");
    let manifest = source.manifest().unwrap();
    assert_eq!(manifest["_from"], url);
    assert_eq!(manifest["_resolved"], url);
    assert_eq!(manifest["_id"], "abbrev@1.1.1");
    let actual = modpkg_ssri::from_data(ABBREV, "sha512")
        .unwrap()
        .to_string();
    assert_eq!(manifest["_integrity"], actual);
    assert_eq!(
        first["versions"]["1.1.1"]["dist"],
        json!({"integrity":actual,"tarball":format!("file:{url}")})
    );
    // npm/pacote v22.0.1 test/remote.js "packument". FileFetcher
    // appends the three metadata fields before its simulated dist.
    let fields: Vec<_> = first["versions"]["1.1.1"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert!(fields.ends_with(&["_integrity", "_resolved", "_from", "dist"]));
    assert_eq!(source.packument("").unwrap(), first);
    let second = source.packument("other").unwrap();
    assert_eq!(second["versions"], first["versions"]);
    assert_eq!(second["dist-tags"], json!({"other":"1.1.1"}));
    let denied = config(temp.path(), &url, "none", false);
    assert!(
        RemoteFetcher::new(&denied, &spec)
            .packument("latest")
            .unwrap_err()
            .contains("EALLOWREMOTE")
    );
}

// pacote/test/remote.js:53. Reuse the first archive across instances only
// through an explicit pin, never through an unverified persistent URL key.
#[test]
fn pinned_packument_is_reused_across_remote_fetchers() {
    use modpkg_pacote::remote::RemoteFetcher;
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = serve(ABBREV.to_vec(), "200 OK");
    let cfg = config(dir.path(), &url, "root", false);
    let anonymous = resolve(None, &url, dir.path()).unwrap();
    let mut first = RemoteFetcher::new(&cfg, &anonymous);
    let pack = first.packument("latest").unwrap();
    server.join().unwrap();
    let pin = pack["versions"]["1.1.1"]["dist"]["integrity"]
        .as_str()
        .unwrap();
    let named = resolve(Some("abbrev"), &url, dir.path()).unwrap();
    let offline = config(dir.path(), &url, "root", true);
    // Unlike pacote/test/remote.js:53 a URL alone cannot identify a
    // previously downloaded archive when a different fetcher is created.
    let mut unpinned = RemoteFetcher::new(&offline, &named);
    assert!(
        unpinned
            .packument("latest")
            .unwrap_err()
            .contains("ENOTCACHED")
    );
    let mut second = unpinned.with_integrity(pin);
    assert_eq!(second.packument("latest").unwrap(), pack);

    // Changing a pin must invalidate even the fetcher's own metadata.
    let other = modpkg_ssri::from_data(b"different", "sha512").unwrap();
    let mut changed = second.with_integrity(&other.to_string());
    assert!(changed.manifest().unwrap_err().contains("ENOTCACHED"));
    let denied = config(dir.path(), &url, "none", true);
    let mut blocked = RemoteFetcher::new(&denied, &named).with_integrity(pin);
    assert!(blocked.manifest().unwrap_err().contains("EALLOWREMOTE"));
}

// test/remote.js:18. Each case owns a loopback listener with one request,
// including /404 and /not-tgz above. The timeout case never sends a response.
#[test]
fn start_server() {
    let tmp = tempfile::tempdir().unwrap();
    let (url, server) = serve_path("/abbrev.tgz", ABBREV.to_vec(), "200 OK");
    let cfg = config(tmp.path(), &url, "root", false);
    let data = modpkg_npm_registry_fetch::get_remote(&url, &cfg).unwrap();
    let log = server.join().unwrap();
    assert!(log.starts_with("get /abbrev.tgz "));
    assert_eq!(data, ABBREV);
    let pin = modpkg_ssri::from_data(ABBREV, "sha512").unwrap();
    pin.check_data(&data).unwrap();
}

fn diagnostics_config(root: &Path, registry: &str) -> Config {
    let env = BTreeMap::from([
        ("MODPKG_LAUNCHER_NODE_VERSION".into(), "v22.14.0".into()),
        ("HOME".into(), root.display().to_string()),
        ("PREFIX".into(), root.display().to_string()),
    ]);
    let opts = BTreeMap::from([
        ("registry".into(), registry.into()),
        ("allow-remote".into(), "root".into()),
        ("cache".into(), root.join("cache").display().to_string()),
        ("fetch-retries".into(), "0".into()),
        ("fetch-timeout".into(), "2000".into()),
        ("npm-session".into(), "ambient-session".into()),
        ("scope".into(), "@ambient".into()),
    ]);
    Config::load_from(root, &env, &opts, None).unwrap()
}

// test/remote.js:53. Preserve the native user agent. Replaying a remote
// archive in another fetcher continues to require an explicit content pin.
#[test]
fn direct_packument_request_metadata() {
    use modpkg_pacote::RemoteFetcher;
    let headers = [
        ("npm-session", "foobarbaz"),
        ("npm-scope", "@npmcli"),
        ("not-referer", "http://example.com"),
    ];
    for pinned in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let (url, server) = serve_path("/abbrev.tgz", ABBREV.to_vec(), "200 OK");
        let registry = url.strip_suffix("abbrev.tgz").unwrap();
        let cfg = diagnostics_config(tmp.path(), registry);
        let anonymous = resolve(None, &url, tmp.path()).unwrap();
        let mut first = RemoteFetcher::new(&cfg, &anonymous).with_headers(&headers);
        let pin = modpkg_ssri::from_data(ABBREV, "sha512")
            .unwrap()
            .to_string();
        if pinned {
            first = first.with_integrity(&pin);
        }
        let pack = first.packument("latest").unwrap();
        let request = server.join().unwrap();
        for (name, value) in headers {
            assert!(request.contains(&format!("\r\n{name}: {value}\r\n")));
        }
        assert!(!request.contains("ambient"));
        assert!(request.contains("\r\npacote-req-type: tarball\r\n"));
        assert!(request.contains(&format!("\r\npacote-pkg-id: remote:{url}\r\n")));
        assert!(request.contains("\r\naccept: */*\r\n"));
        assert_eq!(pack["versions"]["1.1.1"]["dist"]["integrity"], pin);
        let named = resolve(Some("abbrev"), &url, tmp.path()).unwrap();
        let mut again = RemoteFetcher::new(&cfg, &named).with_integrity(&pin);
        assert_eq!(again.packument("latest").unwrap(), pack);
    }
}

#[test]
fn direct_metadata_is_scoped_and_restricted() {
    use modpkg_npm_registry_fetch::get_remote_with_headers;
    use std::io::ErrorKind;
    let tmp = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let registry = format!("http://{}/team/", listener.local_addr().unwrap());
    let cfg = diagnostics_config(tmp.path(), &registry);
    let url = format!("{registry}abbrev.tgz");
    for field in [
        ("authorization", "private"),
        ("cookie", "private"),
        ("host", "example.com"),
        ("npm-session", "value\r\nother: data"),
        ("traceparent", "bad value"),
    ] {
        let err = get_remote_with_headers(&url, &cfg, &[field]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::PermissionDenied);
        assert!(!err.to_string().contains(field.1));
    }
    let field = ("npm-session", "explicit");
    let duplicate = get_remote_with_headers(&url, &cfg, &[field, field]).unwrap_err();
    assert_eq!(duplicate.kind(), ErrorKind::PermissionDenied);
    for other in [
        url.replace("/team/", "/teammate/"),
        url.replace("/team/", "/team/%2f/"),
        url.replace("127.0.0.1", "localhost"),
    ] {
        let err = get_remote_with_headers(&other, &cfg, &[field]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::PermissionDenied);
    }
    listener.set_nonblocking(true).unwrap();
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn ambient_registry_cannot_opt_in_to_direct_metadata() {
    use modpkg_npm_registry_fetch::get_remote_with_headers;
    use std::io::ErrorKind;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let registry = format!("http://{}/team/", listener.local_addr().unwrap());
    let url = format!("{registry}example.tgz");
    let mut env = BTreeMap::from([
        ("HOME".into(), root.display().to_string()),
        ("PREFIX".into(), root.display().to_string()),
    ]);
    let opts = BTreeMap::from([
        ("fetch-retries".into(), "0".into()),
        ("fetch-timeout".into(), "1000".into()),
    ]);
    std::fs::write(root.join(".npmrc"), format!("registry={registry}\n")).unwrap();
    for from_env in [false, true] {
        if from_env {
            env.insert("npm_config_registry".into(), registry.clone());
        }
        let cfg = Config::load_from(root, &env, &opts, None).unwrap();
        assert_eq!(cfg.get("registry"), Some(registry.as_str()));
        let error =
            get_remote_with_headers(&url, &cfg, &[("x-request-id", "fixture")]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::PermissionDenied);
    }
    listener.set_nonblocking(true).unwrap();
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn direct_metadata_size_boundary_and_one_request_scope() {
    use modpkg_npm_registry_fetch::get_remote_with_headers;
    use std::io::ErrorKind;
    let tmp = tempfile::tempdir().unwrap();
    let (url, worker) = serve_path("/team/example.tgz", ABBREV.to_vec(), "200 OK");
    let cfg = diagnostics_config(tmp.path(), url.strip_suffix("example.tgz").unwrap());
    let id = "r".repeat(1024);
    for invalid in ["", "${NAME}", &format!("{id}x")] {
        let err = get_remote_with_headers(&url, &cfg, &[("x-request-id", invalid)]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::PermissionDenied);
    }
    let fields = [("x-request-id", id.as_str()), ("x-correlation-id", "job")];
    let bytes = get_remote_with_headers(&url, &cfg, &fields).unwrap();
    assert_eq!(bytes, ABBREV);
    let request = worker.join().unwrap();
    for (field, value) in fields {
        let line = format!("\r\n{field}: {value}\r\n");
        assert_eq!(request.matches(&line).count(), 1);
    }
    let (other, worker) = serve(ABBREV.to_vec(), "200 OK");
    assert_eq!(get_remote_with_headers(&other, &cfg, &[]).unwrap(), ABBREV);
    let request = worker.join().unwrap();
    assert!(!request.contains("x-request-id"));
    assert!(!request.contains("x-correlation-id"));
}

// npm/pacote v22.0.1 test/remote.js:53, adapted for independently pinned
// content. Both upstream TAP snapshots contain the same packument. The
// transport still uses a native user agent and a caller-provided pin.
#[test]
fn pinned_npm_mirror_retains_source_and_request_metadata() {
    use modpkg_pacote::RemoteFetcher;
    let tmp = tempfile::tempdir().unwrap();
    let (url, server) = serve_path("/abbrev.tgz", ABBREV.to_vec(), "200 OK");
    let registry = url.strip_suffix("abbrev.tgz").unwrap();
    let cfg = diagnostics_config(tmp.path(), registry);
    let original = "https://registry.npmjs.org/abbrev.tgz";
    let anonymous = resolve(None, original, tmp.path()).unwrap();
    let named = resolve(Some("abbrev"), original, tmp.path()).unwrap();
    let snapshot = include_str!("fixtures/abbrev-remote.json")
        .replace("http://localhost:{PORT}/abbrev.tgz", &url);
    let expected: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
    let manifest = &expected["versions"]["1.1.1"];
    let pin = manifest["_integrity"].as_str().unwrap().to_owned();
    let headers = [
        ("npm-session", "foobarbaz"),
        ("npm-scope", "@npmcli"),
        ("not-referer", "http://example.com"),
    ];
    let mut first = RemoteFetcher::new(&cfg, &anonymous)
        .with_registry_mirror(&pin)
        .unwrap()
        .with_headers(&headers);
    assert_eq!(first.packument("latest").unwrap(), expected);
    let request = server.join().unwrap();
    let host = registry.trim_start_matches("http://").trim_end_matches('/');
    let version = "22.0.1";
    let user_agent = format!("pacote/{version} node/v22.14.0");
    let id = format!("remote:{url}");
    for (name, value) in headers.into_iter().chain([
        ("host", host),
        ("accept", "*/*"),
        ("connection", "keep-alive"),
        ("accept-encoding", "gzip,deflate"),
        ("pacote-version", version),
        ("pacote-req-type", "tarball"),
        ("pacote-pkg-id", id.as_str()),
        ("user-agent", user_agent.as_str()),
    ]) {
        assert!(
            request.contains(&format!("\r\n{name}: {value}\r\n")),
            "{name}"
        );
    }
    assert!(!request.contains("ambient"));
    // The only listener is now closed. A second fetch must verify cache bytes.
    let mut second = RemoteFetcher::new(&cfg, &named)
        .with_registry_mirror(&pin)
        .unwrap();
    assert_eq!(second.packument("latest").unwrap(), expected);

    let direct = resolve(None, &url, tmp.path()).unwrap();
    assert!(
        RemoteFetcher::new(&cfg, &direct)
            .with_registry_mirror(&pin)
            .is_err()
    );
    assert!(
        RemoteFetcher::new(&cfg, &anonymous)
            .with_registry_mirror("invalid")
            .is_err()
    );
    let ambient = config(tmp.path(), &url, "root", true);
    assert!(
        RemoteFetcher::new(&ambient, &anonymous)
            .with_registry_mirror(&pin)
            .is_err()
    );
    let home = tmp.path().display().to_string();
    let denied = Config::load_from(
        tmp.path(),
        &BTreeMap::from([("HOME".into(), home.clone()), ("PREFIX".into(), home)]),
        &BTreeMap::from([
            ("registry".into(), registry.into()),
            ("allow-remote".into(), "none".into()),
            ("offline".into(), "true".into()),
        ]),
        None,
    )
    .unwrap();
    assert!(
        RemoteFetcher::new(&denied, &anonymous)
            .with_registry_mirror(&pin)
            .is_err()
    );
}

// npm/pacote test/remote.js:53, without an externally supplied digest.
#[test]
fn mirror_session_reuses_remote_packument_across_names() {
    use modpkg_pacote::remote::RegistryMirror;
    let tmp = tempfile::tempdir().unwrap();
    let (url, server) = serve_path("/abbrev.tgz", ABBREV.to_vec(), "200 OK");
    let registry = url.strip_suffix("abbrev.tgz").unwrap();
    let cfg = diagnostics_config(tmp.path(), registry);
    let original = "https://registry.npmjs.org/abbrev.tgz";
    let anonymous = resolve(None, original, tmp.path()).unwrap();
    let named = resolve(Some("abbrev"), original, tmp.path()).unwrap();
    let snapshot = include_str!("fixtures/abbrev-remote.json")
        .replace("http://localhost:{PORT}/abbrev.tgz", &url);
    let expected: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
    let mut session = RegistryMirror::new(&cfg);
    let headers = [
        ("npm-session", "foobarbaz"),
        ("npm-scope", "@npmcli"),
        ("not-referer", "http://example.com"),
    ];
    assert_eq!(
        session.packument(&anonymous, "latest", &headers).unwrap(),
        expected
    );
    let request = server.join().unwrap();
    let version = "22.0.1";
    let agent = format!("pacote/{version} node/v22.14.0");
    let id = format!("remote:{url}");
    let host = registry.trim_start_matches("http://").trim_end_matches('/');
    for (key, value) in headers.into_iter().chain([
        ("host", host),
        ("accept", "*/*"),
        ("connection", "keep-alive"),
        ("accept-encoding", "gzip,deflate"),
        ("pacote-version", version),
        ("pacote-req-type", "tarball"),
        ("pacote-pkg-id", id.as_str()),
        ("user-agent", agent.as_str()),
    ]) {
        assert!(
            request.contains(&format!("\r\n{key}: {value}\r\n")),
            "{key}"
        );
    }
    assert_eq!(session.packument(&named, "latest", &[]).unwrap(), expected);
    // No process-wide or disk index may pin a mutable URL to a stale digest.
    assert!(
        RegistryMirror::new(&cfg)
            .packument(&named, "latest", &[])
            .is_err()
    );
}
