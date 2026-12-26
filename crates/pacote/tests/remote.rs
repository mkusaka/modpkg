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

fn serve(data: Vec<u8>, status: &'static str) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/example.tgz", listener.local_addr().unwrap());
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
        assert!(request.starts_with("get /example.tgz "));
        assert!(!request.contains("authorization") && !request.contains("fixture-secret"));
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            data.len()
        )
        .unwrap();
        stream.write_all(&data).unwrap();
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
