//! Loopback translation of npm/cli workspaces/libnpmsearch/test/index.js.
use modpkg_config::Config;
use modpkg_libnpmsearch::{Options, search, search_stream, search_url};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

const DEFAULT: &str = "text=oo&size=20&from=0&quality=0.65&popularity=0.98&maintenance=0.5";
const OFFSET: &str = "text=oo&size=20&from=1&quality=0.65&popularity=0.98&maintenance=0.5";

fn registry<T>(query: &str, objects: Value, check: impl FnOnce(&Config) -> T) -> T {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let root = std::env::temp_dir().join(format!(
        "modpkg-search-{}-{}",
        std::process::id(),
        address.port()
    ));
    std::fs::create_dir(&root).unwrap();
    let env = BTreeMap::from([
        ("PREFIX".into(), root.display().to_string()),
        ("HOME".into(), root.display().to_string()),
    ]);
    let defaults = Config::load_from(&root, &env, &BTreeMap::new(), None).unwrap();
    assert_eq!(
        defaults.get("registry"),
        Some("https://registry.npmjs.org/")
    );
    let cli = BTreeMap::from([
        ("registry".into(), format!("http://{address}/")),
        ("fetch-retries".into(), "0".into()),
    ]);
    let cfg = Config::load_from(&root, &env, &cli, None).unwrap();
    let request = thread::spawn(move || {
        let (mut socket, _) = server.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut bytes = Vec::new();
        let mut buf = [0; 1024];
        while !bytes.ends_with(b"\r\n\r\n") {
            let len = socket.read(&mut buf).unwrap();
            assert_ne!(len, 0);
            bytes.extend_from_slice(&buf[..len]);
        }
        let body = json!({"objects":objects}).to_string();
        write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        String::from_utf8(bytes).unwrap()
    });
    let result = check(&cfg);
    std::fs::remove_dir_all(root).unwrap();
    let line = request.join().unwrap();
    assert_eq!(
        line.lines().next().unwrap(),
        format!("GET /-/v1/search?{query} HTTP/1.1")
    );
    result
}

fn basic(query: &str, options: Options) {
    let entries = json!([{"package":{"name":"cool","version":"1.0.0"}},{"package":{"name":"foo","version":"2.0.0"}}]);
    let result = registry(query, entries, |cfg| {
        search(cfg, &["oo".into()], &options).unwrap()
    });
    assert_eq!(
        result,
        vec![
            json!({"name":"cool","version":"1.0.0"}),
            json!({"name":"foo","version":"2.0.0"})
        ]
    );
}
#[test]
fn default_and_custom_registry() {
    for base in ["https://registry.npmjs.org/", "https://mock.reg/"] {
        let url = search_url(base, &["oo".into()], &Options::default()).unwrap();
        assert_eq!(url.as_str(), format!("{base}-/v1/search?{DEFAULT}"));
    }
    basic(DEFAULT, Options::default());
}
#[test]
fn nested_options() {
    basic(OFFSET, Options::parse("from=1").unwrap());
}
#[test]
fn stream() {
    let entries = json!([{"package":{"name":"cool","version":"1.0.0","date":"2024-01-02T01:02:03.000Z"}},{"package":{"name":"foo","version":"2.0.0"}}]);
    registry(DEFAULT, entries, |cfg| {
        let packages = search_stream(cfg, &["oo".into()], &Options::default())
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            packages,
            vec![
                json!({"name":"cool","version":"1.0.0","date":"2024-01-02T01:02:03.000Z"}),
                json!({"name":"foo","version":"2.0.0"})
            ]
        );
    });
}
#[test]
fn limit_offset_and_weights() {
    for (query, opts) in [
        (
            "text=oo&size=3&from=0&quality=0.65&popularity=0.98&maintenance=0.5",
            "limit=3",
        ),
        (OFFSET, "from=1"),
        (
            "text=oo&size=20&from=0&quality=1&popularity=2&maintenance=3",
            "quality=1&popularity=2&maintenance=3",
        ),
        (
            "text=oo&size=20&from=0&quality=1&popularity=0&maintenance=0",
            "sortBy=quality",
        ),
        (
            "text=oo&size=20&from=0&quality=0&popularity=1&maintenance=0",
            "sortBy=popularity",
        ),
        (
            "text=oo&size=20&from=0&quality=0&popularity=0&maintenance=1",
            "sortBy=maintenance",
        ),
        (DEFAULT, "sortBy=optimal"),
    ] {
        let mut entries = vec![json!({"package":{"name":"cool","version":"1.0.0"}}); 4];
        if query == OFFSET {
            entries[1]["package"]["version"] = "1.1.0".into();
        }
        let results = registry(query, json!(entries), |cfg| {
            search(cfg, &["oo".into()], &Options::parse(opts).unwrap()).unwrap()
        });
        assert_eq!(results.len(), 4);
        assert_eq!(results[1], entries[1]["package"]);
    }
}
#[test]
fn detailed_format() {
    let query = "text=oo&size=20&from=0&quality=0&popularity=0&maintenance=1";
    let entries = json!([
        {"package":{"name":"cool","version":"1.0.0"},"score":{"final":0.9237841281241451,"detail":{"quality":0.9270640902288084,"popularity":0.8484861649808381,"maintenance":0.9962706951777409}},"searchScore":100000.914},
        {"package":{"name":"ok","version":"2.0.0"},"score":{"final":0.9237841281451,"detail":{"quality":0.9270602288084,"popularity":0.8461649808381,"maintenance":0.9706951777409}},"searchScore":1000.91}
    ]);
    let opts = Options::parse("sortBy=maintenance&detailed=true").unwrap();
    let results = registry(query, entries.clone(), |cfg| {
        search(cfg, &["oo".into()], &opts).unwrap()
    });
    assert_eq!(json!(results), entries);
}
#[test]
fn multiple_terms() {
    let query = "text=foo+bar%3Abaz+quux%3F%3D&size=1&from=0&quality=1&popularity=2&maintenance=3";
    let opts = Options::parse("limit=1&quality=1&popularity=2&maintenance=3").unwrap();
    registry(query, json!([]), |cfg| {
        assert!(
            search(
                cfg,
                &["foo".into(), "bar:baz".into(), "quux?=".into()],
                &opts
            )
            .unwrap()
            .is_empty()
        );
    });
}

#[test]
fn stream_checks_each_package_on_demand() {
    let entries = json!([{"package":{"name":"cool"}}, {"score":0}]);
    registry(DEFAULT, entries, |cfg| {
        let mut packages = search_stream(cfg, &["oo".into()], &Options::default()).unwrap();
        assert_eq!(packages.next().unwrap().unwrap(), json!({"name":"cool"}));
        assert_eq!(
            packages.next().unwrap().unwrap_err(),
            "missing search package"
        );
        assert!(packages.next().is_none());
    });
}
