//! Large, uncompressed gzip fixtures force the private spool path without
//! requiring random data or contacting any external service.
use flate2::{Compression, write::GzEncoder};
use modpkg_config::Config;
use modpkg_pacote::{
    extracted::extract_verified,
    remote::{verified_registry, verified_remote},
};
use modpkg_ssri::{Integrity, from_data};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    thread,
};

const PAYLOAD: u64 = 4 * 1024 * 1024 + 512;

fn archive() -> Vec<u8> {
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::none()));
    let mut header = tar::Header::new_gnu();
    header.set_size(PAYLOAD);
    header.set_mode(0o644);
    tar.append_data(
        &mut header,
        "package/data",
        std::io::Read::take(std::io::repeat(42), PAYLOAD),
    )
    .unwrap();
    tar.into_inner().unwrap().finish().unwrap()
}
fn serve(bytes: Vec<u8>, length: usize) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/archive.tgz", listener.local_addr().unwrap());
    let worker = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut headers).unwrap(), 0);
        }
        assert!(headers.starts_with("GET /archive.tgz "));
        assert!(!headers.to_ascii_lowercase().contains("authorization:"));
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {length}\r\n\r\n"
        )
        .unwrap();
        socket.write_all(&bytes).unwrap();
    });
    (url, worker)
}
fn config(root: &Path, offline: bool) -> Config {
    Config::load_from(
        root,
        &BTreeMap::new(),
        &BTreeMap::from([
            ("cache".into(), root.join("cache").display().to_string()),
            ("offline".into(), offline.to_string()),
            ("allow-remote".into(), "root".into()),
            ("fetch-timeout".into(), "30000".into()),
            ("fetch-retries".into(), "0".into()),
        ]),
        None,
    )
    .unwrap()
}

#[test]
fn verified_download_and_cache_are_isolated_from_later_changes() {
    let root = tempfile::tempdir().unwrap();
    let cfg = config(root.path(), false);
    let offline = config(root.path(), true);
    let bytes = archive();
    let hash = from_data(&bytes, "sha512").unwrap();
    let sri = hash.to_string();
    let size = bytes.len();
    let (url, worker) = serve(bytes, size);
    let registry = url.strip_suffix("archive.tgz").unwrap();
    let first = verified_registry(&cfg, registry, &url, &sri).unwrap();
    worker.join().unwrap();
    let hit = verified_registry(&offline, registry, &url, &sri).unwrap();
    let hex = hash.hex_digest();
    let path = cfg
        .cache()
        .join("content-v2/sha512")
        .join(&hex[..2])
        .join(&hex[2..4])
        .join(&hex[4..]);
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len((size - 1) as u64)
        .unwrap();
    assert!(verified_registry(&offline, registry, &url, &sri).is_err());
    for snapshot in [first, hit] {
        assert!(snapshot.as_slice().is_none());
        assert_eq!(snapshot.size(), size as u64);
        let dest = tempfile::tempdir().unwrap();
        extract_verified(snapshot, &sri, dest.path(), None).unwrap();
        assert_eq!(dest.path().join("data").metadata().unwrap().len(), PAYLOAD);
    }
    let replacement = archive();
    let (url, worker) = serve(replacement, size);
    let repaired = verified_remote(&cfg, &url, &sri).unwrap();
    worker.join().unwrap();
    assert!(repaired.as_slice().is_none());
    assert_eq!(
        verified_remote(&offline, &url, &sri).unwrap().digest(),
        &hash
    );
}

#[test]
fn corrupt_or_truncated_download_cannot_publish() {
    let root = tempfile::tempdir().unwrap();
    let cfg = config(root.path(), false);
    let mut bytes = archive();
    let sri = from_data(&bytes, "sha384").unwrap().to_string();
    let pin = Integrity::parse(&sri).unwrap();
    let len = bytes.len();
    bytes[len - 2] ^= 1;
    let (url, worker) = serve(bytes, len);
    let error = verified_remote(&cfg, &url, &sri).err().unwrap();
    worker.join().unwrap();
    assert!(error.to_string().contains("EINTEGRITY"), "{error}");
    assert!(
        modpkg_cacache::has_content(&cfg.cache(), &pin)
            .unwrap()
            .is_none()
    );
    let mut bytes = archive();
    bytes.truncate(len - 100);
    let (url, worker) = serve(bytes, len);
    assert!(verified_remote(&cfg, &url, &sri).is_err());
    worker.join().unwrap();
    assert!(
        modpkg_cacache::has_content(&cfg.cache(), &pin)
            .unwrap()
            .is_none()
    );
}
