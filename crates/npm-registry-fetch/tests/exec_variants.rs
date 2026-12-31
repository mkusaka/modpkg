//! Real public exec compact/full HTTP records for pinned npm's request cache.
use modpkg_cacache::entry_index::{HTTP_KEY, bucket_entries, bucket_path, read_entry};
use modpkg_config::Config;
use modpkg_npm_registry_fetch::metadata::{exec_packument, packument};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    time::Duration,
};

const COMPACT: &str = "application/vnd.npm.install-v1+json; q=1.0, application/json; q=0.8, */*";

#[test]
fn cold_exec_resolves_actual_abbreviated_input_and_seeds_each_response_only_as_received() {
    let tmp = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let registry = format!("http://{}/", listener.local_addr().unwrap());
    let url = format!("{registry}desk-note");
    let tarball = format!("{url}/-/desk-note-1.0.0.tgz");
    let json = json!({"name":"desk-note","versions":{"1.0.0":{"name":"desk-note","version":"1.0.0","dist":{"tarball":tarball}}}});
    let compact = serde_json::to_vec(&json).unwrap();
    let mut whole = json;
    whole["readme"] = "Full document only".into();
    let full = serde_json::to_vec(&whole).unwrap();
    let served = [compact.clone(), full.clone()];
    let origin = std::thread::spawn(move || {
        for (i, body) in served.iter().enumerate() {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(6)))
                .unwrap();
            let mut r = BufReader::new(&mut stream);
            let mut headers = String::new();
            let mut row = String::new();
            loop {
                row.clear();
                assert_ne!(r.read_line(&mut row).unwrap(), 0);
                if row == "\r\n" {
                    break;
                }
                headers.push_str(&row.to_ascii_lowercase());
            }
            let expected = if i == 0 { COMPACT } else { "application/json" };
            assert!(
                headers.contains(&format!("accept: {expected}\r\n")),
                "{headers}"
            );
            let typ = if i == 0 {
                "application/vnd.npm.install-v1+json"
            } else {
                "application/json"
            };
            write!(stream,"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: {typ}\r\nCache-Control: public, max-age=300\r\nContent-Length: {}\r\n\r\n",body.len()).unwrap();
            stream.write_all(body).unwrap();
        }
    });
    let config = BTreeMap::from([
        (
            "cache".to_owned(),
            tmp.path().join("cache").to_string_lossy().into_owned(),
        ),
        ("registry".to_owned(), registry),
    ]);
    let cfg = Config::load_from(tmp.path(), &BTreeMap::new(), &config, None).unwrap();
    let selected = std::cell::Cell::new(0);
    let actual = exec_packument(&url, &cfg, &|document| {
        selected.set(selected.get() + 1);
        assert!(document.get("readme").is_none());
        assert_eq!(document["versions"]["1.0.0"]["name"], "desk-note");
        Ok(())
    })
    .unwrap();
    assert_eq!(selected.get(), 1);
    assert_eq!(actual, whole);
    origin.join().unwrap();
    let key = format!("{HTTP_KEY}{url}");
    let rows = bucket_entries(&bucket_path(&cfg.cache(), &key).unwrap()).unwrap();
    assert_eq!(rows.len(), 2);
    for ((entry, accept), expected) in rows
        .iter()
        .zip([COMPACT, "application/json"])
        .zip([compact, full])
    {
        assert_eq!(entry["metadata"]["reqHeaders"]["accept"], accept);
        assert_eq!(read_entry(&cfg.cache(), entry).unwrap(), expected);
    }
    let mut offline = config;
    offline.insert("offline".into(), "true".into());
    let cfg = Config::load_from(tmp.path(), &BTreeMap::new(), &offline, None).unwrap();
    assert_eq!(packument(&url, &cfg).unwrap(), whole);
    assert_eq!(
        exec_packument(&url, &cfg, &|_: &Value| panic!("offline request")).unwrap(),
        whole
    );
}
