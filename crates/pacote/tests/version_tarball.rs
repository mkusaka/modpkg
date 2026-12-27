//! Regression cases for pacote's RegistryFetcher -> RemoteFetcher path when
//! a lock supplies only the version. All requests stay on loopback.
use modpkg_cacache::entry_index::{HTTP_KEY, find};
use modpkg_config::Config;
use modpkg_pacote::remote::version_tarball;
use modpkg_ssri::{Integrity, from_data};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
};

const BODY: &[u8] = b"synthetic tarball bytes";

fn config(root: &Path, offline: bool) -> Config {
    let env = BTreeMap::from([
        ("HOME".into(), root.display().to_string()),
        ("PREFIX".into(), root.display().to_string()),
    ]);
    let cli = BTreeMap::from([
        ("cache".into(), root.join("cache").display().to_string()),
        ("offline".into(), offline.to_string()),
        ("fetch-retries".into(), "0".into()),
        ("fetch-timeout".into(), "3000".into()),
    ]);
    Config::load_from(root, &env, &cli, None).unwrap()
}

fn digest(bytes: &[u8]) -> String {
    from_data(bytes, "sha512").unwrap().to_string()
}

fn serve(policy: &'static str) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/demo.tgz", listener.local_addr().unwrap());
    let thread = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&socket);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.starts_with("GET /demo.tgz "));
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
        }
        write!(socket, "HTTP/1.1 200 OK\r\nCache-Control: {policy}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", BODY.len()).unwrap();
        socket.write_all(BODY).unwrap();
    });
    (url, thread)
}

fn assert_uncached(cfg: &Config, url: &str) {
    let cache = cfg.cache();
    let integrity = Integrity::parse(&digest(BODY)).unwrap();
    assert!(find(&cache, &format!("{HTTP_KEY}{url}")).unwrap().is_none());
    assert!(
        modpkg_cacache::has_content(&cache, &integrity)
            .unwrap()
            .is_none()
    );
}

#[test]
fn noncacheable_response_is_verified_without_persisting_content_or_url() {
    for policy in ["no-store", "private, max-age=60"] {
        let temp = tempfile::tempdir().unwrap();
        let online = config(temp.path(), false);
        let offline = config(temp.path(), true);
        let (url, thread) = serve(policy);
        let sri = digest(BODY);
        assert_eq!(version_tarball(&online, &url, &sri).unwrap(), BODY);
        thread.join().unwrap();
        assert_uncached(&online, &url);
        let error = version_tarball(&offline, &url, &sri).unwrap_err();
        assert!(error.to_string().contains("ENOTCACHED"), "{error}");
    }
}

#[test]
fn online_digest_mismatch_never_publishes_an_entry() {
    for policy in ["public", "no-store"] {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config(temp.path(), false);
        let (url, thread) = serve(policy);
        let error = version_tarball(&cfg, &url, &digest(b"expected")).unwrap_err();
        thread.join().unwrap();
        assert!(error.to_string().contains("EINTEGRITY"), "{error}");
        assert_uncached(&cfg, &url);
    }
}

#[test]
fn offline_url_hit_must_also_match_the_manifest_digest() {
    let temp = tempfile::tempdir().unwrap();
    let online = config(temp.path(), false);
    let offline = config(temp.path(), true);
    let (url, thread) = serve("public");
    let sri = digest(BODY);
    assert_eq!(version_tarball(&online, &url, &sri).unwrap(), BODY);
    thread.join().unwrap();
    let error = version_tarball(&offline, &url, &digest(b"other")).unwrap_err();
    assert!(error.to_string().contains("EINTEGRITY"), "{error}");
    assert_eq!(version_tarball(&offline, &url, &sri).unwrap(), BODY);
}
