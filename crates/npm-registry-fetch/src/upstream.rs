//! npm-registry-fetch v20.0.1. Credentials are checked on constructed
//! HTTPS headers only. HTTP tests use a single-use loopback listener.
use super::*;
use serde_json::json;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
};
fn config(root: &std::path::Path, settings: &[(&str, &str)]) -> Config {
    let home = root.display().to_string();
    let env = BTreeMap::from([("HOME".into(), home.clone()), ("PREFIX".into(), home)]);
    let cli = settings
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    Config::load_from(root, &env, &cli, None).unwrap()
}
fn settings(pairs: &[(&str, &str)]) -> Config {
    config(tempfile::tempdir().unwrap().path(), pairs)
}
fn header(url: &str, c: &Config) -> Option<ureq::http::HeaderValue> {
    auth::authorization(&checked_url(url).unwrap(), c).unwrap()
}
const BASE: &str = "https://my.custom.registry/here/";
#[test]
fn basic_auth() {
    let c = settings(&[
        ("//my.custom.registry/here/:username", "user"),
        ("//my.custom.registry/here/:_password", "cGFzcw=="),
    ]);
    let h = header(&format!("{BASE}hello"), &c).unwrap();
    assert!(h.is_sensitive());
    assert_eq!(h, "Basic dXNlcjpwYXNz");
    assert_eq!(basic_username(BASE, &c).unwrap().as_deref(), Some("user"));
}
#[test]
fn token_auth() {
    let c = settings(&[
        ("//my.custom.registry/here/:_authToken", "c0ffee"),
        ("//my.custom.registry/:_authToken", "fallback"),
        ("//my.custom.registry/here/:token", "nope"),
    ]);
    let h = header(&format!("{BASE}/foo/-/foo.tgz"), &c).unwrap();
    assert_eq!(h, "Bearer c0ffee");
    assert!(h.is_sensitive());
    assert!(basic_username(BASE, &c).unwrap().is_none());
}
#[test]
fn encoded_auth() {
    for auth in ["c0ffee", "Zm9vOmJhcg=="] {
        let c = settings(&[
            ("//my.custom.registry/:_auth", "decafbad"),
            ("//my.custom.registry/here/:_auth", auth),
        ]);
        assert_eq!(
            header(&format!("{BASE}asdf/foo/bar/baz"), &c).unwrap(),
            format!("Basic {auth}")
        );
    }
}
#[test]
fn encoded_auth_wins() {
    let c = settings(&[
        ("//registry/:_auth", "bm90OmZvb2Jhcg=="),
        ("//registry/:username", "foo"),
        ("//registry/:_password", "YmFy"),
    ]);
    assert_eq!(
        header("https://registry/pkg/-/pkg-1.2.3.tgz", &c).unwrap(),
        "Basic bm90OmZvb2Jhcg=="
    );
}
#[test]
fn different_host() {
    let c = settings(&[
        ("registry", BASE),
        ("//my.custom.registry/here/:_authToken", "c0ffee"),
    ]);
    for url in [
        "https://some.other.host/hello",
        "https://my.custom.registry/hereafter/pkg",
        "https://my.custom.registry:8443/here/pkg",
    ] {
        assert!(header(url, &c).is_none());
    }
}
#[test]
fn uri_required() {
    for invalid in [
        "",
        "https://example.org/\nname",
        "https://example.org\\path",
    ] {
        assert!(basic_username(invalid, &Config::default()).is_err());
    }
}
#[test]
fn unrelated_options() {
    let c = settings(&[
        ("scope", "@asdf"),
        ("@asdf:registry", "https://other-registry/"),
        ("//localhost:15443:_authToken", "wrong"),
        ("//localhost:15443/foo:_authToken", "correct bearer token"),
        ("//localhost:_authToken", "wrong"),
        ("//other-registry:_authToken", "wrong"),
    ]);
    assert_eq!(
        header("https://localhost:15443/foo/@asdf/bar/-/bar-1.2.3.tgz", &c).unwrap(),
        "Bearer correct bearer token"
    );
}

#[test]
fn pick_registry_scopes() {
    let scoped = "https://my.scoped.registry/here/";
    assert_eq!(
        pick_registry("foo@1.2.3", &settings(&[])),
        "https://registry.npmjs.org/"
    );
    for scope in ["@myscope", "myscope", "@otherscope"] {
        let c = settings(&[
            ("registry", BASE),
            ("scope", scope),
            ("@myscope:registry", scoped),
            ("@explicit:registry", "https://explicit.example/"),
        ]);
        assert_eq!(
            pick_registry("foo@1.2.3", &c),
            if scope == "@otherscope" { BASE } else { scoped }
        );
        assert_eq!(
            pick_registry("@user/foo@1.2.3", &c),
            if scope == "@otherscope" { BASE } else { scoped }
        );
        assert_eq!(
            pick_registry("@explicit/foo", &c),
            "https://explicit.example/"
        );
    }
}
// npm/npm-registry-fetch v20.0.1 test/index.js "query strings" and
// lib/index.js Object.keys(q) with node:querystring.parse.
#[test]
fn string_queries_merge_array_values_before_setting_search_params() {
    let c = settings(&[("registry", BASE)]);
    let uri = "/hello?a=1&a=2&orig=1";
    let query = "z=one+two&10=x&2=y&a=new&%7A=%2B&01=first&blank";
    let url = request_url_with_query_string(uri, None, &c, query).unwrap();
    let expected = "a=new&orig=1&2=y&10=x&z=one+two%2C%2B&01=first&blank=";
    assert_eq!(url.query(), Some(expected));

    let plain = request_url_with_query_string("/hello", None, &c, query).unwrap();
    let expected = "2=y&10=x&z=one+two%2C%2B&a=new&01=first&blank=";
    assert_eq!(plain.query(), Some(expected));
    for (raw, expected) in [
        ("who=wor ld", Some("who=wor+ld")),
        ("=text", Some("=text")),
        ("blank", Some("blank=")),
        ("a=one=a", Some("a=one%3Da")),
        ("", None),
        ("&", None),
    ] {
        let plain = request_url_with_query_string("/hello", None, &c, raw).unwrap();
        assert_eq!(plain.query(), expected, "{raw}");
    }
    let replaced = request_url_with_query_string(uri, None, &c, "a=one").unwrap();
    assert_eq!(replaced.query(), Some("a=one&orig=1"));

    for query in ["a=x&%61=y&a=&%61=z", "%61=x&a=y&%61=&a=z"] {
        let url = request_url_with_query_string("/hello", None, &c, query).unwrap();
        assert_eq!(url.query(), Some("a=x%2Cy%2C%2Cz"));
    }

    let query = format!("{}last=ok&ignored=yes", "&".repeat(999));
    let url = request_url_with_query_string(uri, None, &c, &query).unwrap();
    assert_eq!(url.query(), Some("a=1&a=2&orig=1&last=ok"));
}

// npm/npm-registry-fetch v20.0.1 test/index.js "query strings" and
// lib/index.js URLSearchParams.set, at querystring.parse's 1000-pair limit.
#[test]
fn large_queries_keep_untouched_duplicates_and_first_replacement_positions() {
    let c = settings(&[("registry", BASE)]);
    let uri = "/hello?a=old&u=1&a=old&u=2&b=x";
    let mut parts: Vec<_> = (0..997).map(|i| format!("a{i}={i}")).collect();
    parts.push("b=last&a=one&%61=two&extra=gone".into());
    let url = request_url_with_query_string(uri, None, &c, &parts.join("&")).unwrap();
    let query = url.query().unwrap();
    assert!(query.starts_with("a=one%2Ctwo&u=1&u=2&b=last&a0=0&"));
    assert!(query.ends_with("&a995=995&a996=996"));
    assert_eq!(url.query_pairs().count(), 1001);

    let fields = [
        ("x", None),
        ("y", Some("1")),
        ("x", Some("2")),
        ("y", None),
        ("y", Some("3")),
    ];
    let url = request_url("/hello", None, &c, &fields).unwrap();
    assert_eq!(url.query(), Some("y=3&x=2"));
}

// npm/npm-registry-fetch v20.0.1 test/index.js "query strings":
// URLSearchParams.set encodes added parameters after existing entries.
#[test]
fn appended_query_fields_preserve_empty_and_reserved_characters() {
    let fields = [
        ("z", Some("old")),
        ("10", Some("")),
        ("2", Some("a+b")),
        ("z", Some("a & b")),
        ("blank", None),
        ("", Some("x=y")),
    ];
    let c = settings(&[("registry", BASE)]);
    for (uri, prefix) in [("/hello", ""), ("/hello?q=one%20two", "q=one+two&")] {
        let url = request_url(uri, None, &c, &fields).unwrap();
        let expected = format!("{prefix}2=a%2Bb&10=&z=a+%26+b&=x%3Dy");
        assert_eq!(url.query(), Some(expected.as_str()));
    }
}

// npm/npm-registry-fetch v20.0.1 lib/index.js handles a fully qualified
// URI independently of the configured registry, including opts.query.
#[test]
fn absolute_request_query_preserves_the_supplied_origin_and_path() {
    let c = settings(&[("registry", BASE)]);
    let raw = "https://CDN.example:443/x%2Fy?a=1&b=2&a=3";
    let url = request_url(raw, None, &c, &[("a", Some("new value"))]).unwrap();
    assert_eq!(url.as_str(), "https://cdn.example/x%2Fy?a=new+value&b=2");
    for invalid in ["ftp://cdn.example/x", "https://cdn.example/x#fragment"] {
        assert!(request_url(invalid, None, &c, &[]).is_err());
    }
}

#[test]
fn query_strings() {
    let c = settings(&[("registry", BASE)]);
    for (input, query, expected) in [
        (
            "/hello?hi=there",
            vec![("who", Some("wor ld"))],
            vec![("hi", "there"), ("who", "wor ld")],
        ),
        (
            "/hello",
            vec![("hi", None), ("who", Some("wor ld"))],
            vec![("who", "wor ld")],
        ),
        (
            "/hello?a=1&a=2&b=3",
            vec![("a", Some("x&y"))],
            vec![("a", "x&y"), ("b", "3")],
        ),
    ] {
        let u = request_url(input, None, &c, &query).unwrap();
        assert_eq!(u.path(), "/here/hello");
        assert_eq!(
            u.query_pairs().collect::<Vec<_>>(),
            expected
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect::<Vec<_>>()
        );
    }
    for bad in [
        "//bad.example",
        "/%2e%2e/escape",
        "/pkg#id",
        "file:///pkg",
        "https://user:p@example.org/pkg",
    ] {
        assert!(request_url(bad, None, &c, &[]).is_err(), "{bad}");
    }
}
struct Received {
    line: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}
fn receive(listener: &TcpListener) -> Received {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut socket = loop {
        match listener.accept() {
            Ok((socket, _)) => break socket,
            Err(e) if e.kind() == ErrorKind::WouldBlock && std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(2))
            }
            Err(e) => panic!("expected loopback request: {e}"),
        }
    };
    socket.set_nonblocking(false).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    let mut reader = BufReader::new(&socket);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut headers = BTreeMap::new();
    for item in reader.by_ref().lines() {
        let item = item.unwrap();
        if item.is_empty() {
            break;
        }
        let (k, v) = item.split_once(':').unwrap();
        headers.insert(k.to_ascii_lowercase(), v.trim().to_string());
    }
    let mut body = vec![
        0;
        headers
            .get("content-length")
            .map_or(0, |s| s.parse().unwrap())
    ];
    reader.read_exact(&mut body).unwrap();
    if headers
        .get("transfer-encoding")
        .is_some_and(|v| v == "chunked")
    {
        loop {
            let mut len = String::new();
            reader.read_line(&mut len).unwrap();
            let len = usize::from_str_radix(len.trim(), 16).unwrap();
            let offset = body.len();
            body.resize(offset + len, 0);
            reader.read_exact(&mut body[offset..]).unwrap();
            let mut crlf = [0; 2];
            reader.read_exact(&mut crlf).unwrap();
            assert_eq!(&crlf, b"\r\n");
            if len == 0 {
                break;
            }
        }
    }
    if headers.get("content-encoding").is_some_and(|v| v == "gzip") {
        let mut decoded = Vec::new();
        flate2::read::GzDecoder::new(body.as_slice())
            .read_to_end(&mut decoded)
            .unwrap();
        body = decoded;
    }
    let response = if body.is_empty() {
        br#"{"hello":"world"}"#.as_slice()
    } else {
        body.as_slice()
    };
    write!(socket,"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",response.len()).unwrap();
    socket.write_all(response).unwrap();
    Received {
        line,
        headers,
        body,
    }
}
fn server(count: usize) -> (String, std::thread::JoinHandle<Vec<Received>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}/here/", listener.local_addr().unwrap());
    (
        base,
        std::thread::spawn(move || (0..count).map(|_| receive(&listener)).collect()),
    )
}
#[test]
fn methods() {
    let (base, worker) = server(4);
    let c = settings(&[("registry", &base)]);
    let url = request_url("/hello", None, &c, &[]).unwrap();
    let raw = url.as_str();
    let hello = br#"{"hello":"world"}"#;
    assert_eq!(get_with_config(raw, &c).unwrap(), hello);
    assert_eq!(post_json(raw, &c, hello).unwrap(), hello);
    assert_eq!(post_bytes(raw, &c, b"hello").unwrap(), b"hello");
    delete(raw, &c).unwrap();
    let req = worker.join().unwrap();
    for (r, m) in req.iter().zip(["GET", "POST", "POST", "DELETE"]) {
        assert!(r.line.starts_with(&format!("{m} /here/hello ")));
        assert!(!r.headers.contains_key("authorization"));
    }
    assert_eq!(req[1].headers["content-type"], "application/json");
    assert_eq!(req[1].body, hello);
    assert_eq!(req[2].headers["content-type"], "application/octet-stream");
    assert_eq!(req[2].body, b"hello");
}
#[test]
fn spec_selects_registry() {
    let (main, a) = server(1);
    let (scoped, b) = server(2);
    for (spec, scope, want) in [
        ("pkg@1.2.3", "", &main),
        ("pkg@1.2.3", "@myscope", &scoped),
        ("@myscope/pkg@1.2.3", "", &scoped),
    ] {
        let c = settings(&[
            ("registry", &main),
            ("@myscope:registry", &scoped),
            ("scope", scope),
        ]);
        let url = request_url("/pkg", Some(spec), &c, &[]).unwrap();
        assert_eq!(url.as_str(), format!("{want}pkg"));
        get_with_config(url.as_str(), &c).unwrap();
    }
    assert_eq!(a.join().unwrap().len(), 1);
    assert_eq!(b.join().unwrap().len(), 2);
}
#[test]
fn request_headers() {
    let (base, worker) = server(3);
    let c = settings(&[
        ("registry", &base),
        ("npm-session", "foobarbaz"),
        ("scope", "@foo"),
        ("user-agent", "agent of use"),
        ("npm-command", "hello-world"),
        ("auth-type", "auth"),
    ]);
    let raw = format!("{base}hello");
    get_with_config(&raw, &c).unwrap();
    get_remote(&raw, &c).unwrap();
    get_with_config(&raw, &settings(&[("registry", &base)])).unwrap();
    let requests = worker.join().unwrap();
    for (k, v) in [
        ("npm-session", "foobarbaz"),
        ("npm-scope", "@foo"),
        ("user-agent", "agent of use"),
        ("npm-command", "hello-world"),
        ("npm-auth-type", "auth"),
    ] {
        assert_eq!(
            requests[0].headers.get(k).map(String::as_str),
            Some(v),
            "{k}"
        );
        assert_ne!(requests[1].headers.get(k).map(String::as_str), Some(v));
    }
    assert!(!requests[2].headers.contains_key("npm-auth-type"));
}
#[test]
fn verify_response() {
    let (base, worker) = server(2);
    let c = settings(&[("registry", &base)]);
    let data = br#"{"hello":"world"}"#;
    for payload in [data.as_slice(), b"other"] {
        let sri = modpkg_ssri::Integrity::parse(
            &modpkg_ssri::from_data(payload, "sha512")
                .unwrap()
                .to_string(),
        )
        .unwrap();
        let result = get_verified(&base, &c, &sri);
        if payload == data {
            assert_eq!(result.unwrap(), data)
        } else {
            assert!(result.unwrap_err().to_string().contains("EINTEGRITY"))
        }
    }
    worker.join().unwrap();
}
#[test]
fn cache_modes() {
    for mode in ["prefer-offline", "offline", "prefer-online"] {
        let (base, worker) = server(if mode == "prefer-online" { 2 } else { 1 });
        let d = tempfile::tempdir().unwrap();
        let first = config(d.path(), &[("registry", &base), ("fetch-retries", "0")]);
        let second = config(
            d.path(),
            &[("registry", &base), (mode, "true"), ("fetch-retries", "0")],
        );
        let target = format!("{base}hello");
        assert_eq!(
            metadata::packument(&target, &first).unwrap(),
            json!({"hello":"world"})
        );
        assert!(first.cache().is_dir());
        assert_eq!(
            metadata::packument(&target, &second).unwrap(),
            json!({"hello":"world"})
        );
        worker.join().unwrap();
    }
}
#[test]
fn offline_miss() {
    let d = tempfile::tempdir().unwrap();
    let c = config(d.path(), &[("offline", "true")]);
    assert!(
        metadata::packument("http://127.0.0.1:1/missing", &c)
            .unwrap_err()
            .contains("ENOTCACHED")
    );
}

#[test]
fn write_queries_bypass_cache() {
    let (base, worker) = server(6);
    let d = tempfile::tempdir().unwrap();
    let c = config(d.path(), &[("registry", &base), ("prefer-offline", "true")]);
    for _ in 0..2 {
        for u in [
            request_url("/writeTrueTest?write=true", None, &c, &[]),
            request_url("/writeTrueTest", None, &c, &[("write", Some("true"))]),
            request_url(
                "/writeTrueTest",
                None,
                &c,
                &[("write", Some(&true.to_string()))],
            ),
        ] {
            assert_eq!(
                metadata::packument(u.unwrap().as_str(), &c).unwrap(),
                json!({"hello":"world"})
            );
        }
    }
    for req in worker.join().unwrap() {
        assert!(req.line.starts_with("GET /here/writeTrueTest?write=true "));
    }
}
#[test]
fn request_metadata_does_not_cross_paths_or_origins() {
    let (base, first) = server(1);
    let (other, second) = server(1);
    let c = settings(&[
        ("registry", &base),
        ("npm-session", "private-session"),
        ("npm-command", "install"),
    ]);
    let sibling = Url::parse(&base).unwrap().join("/hereafter/hello").unwrap();
    get_with_config(sibling.as_str(), &c).unwrap();
    get_with_config(&other, &c).unwrap();
    for worker in [first, second] {
        let req = worker.join().unwrap().pop().unwrap();
        for key in ["npm-session", "npm-command", "authorization", "npm-otp"] {
            assert!(!req.headers.contains_key(key));
        }
    }
}

#[test]
fn scoped_credentials_never_go_over_plain_http() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let registry = format!("http://{addr}/here/");
    let key = format!("//{addr}/here/:_authToken");
    let c = settings(&[
        ("registry", &registry),
        (&key, "private-token"),
        ("fetch-retries", "0"),
        ("fetch-timeout", "200"),
    ]);
    for result in [
        get_with_config(&registry, &c),
        post_json(&registry, &c, b"{}"),
        put_json(&registry, &c, b"{}"),
        delete(&registry, &c),
    ] {
        let err = result.unwrap_err();
        assert_eq!(err.kind(), ErrorKind::PermissionDenied);
        assert!(!err.to_string().contains("private-token"));
    }
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn stream_bodies() {
    let (base, worker) = server(4);
    let c = settings(&[("registry", &base)]);
    let url = format!("{base}hello");
    let hello = br#"{"hello":"world"}"#;
    assert_eq!(
        post_stream(&url, &c, io::Cursor::new(hello), false).unwrap(),
        hello
    );
    assert_eq!(post_gzip_json(&url, &c, hello).unwrap(), hello);
    assert_eq!(
        post_stream(&url, &c, b"hello".as_slice(), true).unwrap(),
        b"hello"
    );
    let parts = hello[..5].chain(&hello[5..]);
    assert_eq!(post_stream(&url, &c, parts, true).unwrap(), hello);
    for (index, req) in worker.join().unwrap().iter().enumerate() {
        assert!(req.line.starts_with("POST /here/hello "));
        assert_eq!(req.headers["transfer-encoding"], "chunked");
        assert_eq!(
            req.headers["content-type"],
            if index == 1 {
                "application/json"
            } else {
                "application/octet-stream"
            }
        );
        assert_eq!(
            req.headers.get("content-encoding").map(String::as_str),
            (index != 0).then_some("gzip")
        );
        assert_eq!(
            req.body,
            if index == 2 {
                b"hello".as_slice()
            } else {
                hello.as_slice()
            }
        );
    }
}

#[test]
fn global_auth() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let registry = "https://different.registry/";
    let basic = settings(&[
        ("registry", registry),
        ("//different.registry/:username", "globaluser"),
        (
            "//different.registry/:_password",
            &STANDARD.encode("globalpass"),
        ),
        ("//my.custom.registry/here/:username", "user"),
        (
            "//my.custom.registry/here/:_password",
            &STANDARD.encode("pass"),
        ),
    ]);
    assert_eq!(
        get_auth(registry, &basic).unwrap().unwrap(),
        format!("Basic {}", STANDARD.encode("globaluser:globalpass"))
    );
    assert_eq!(
        basic_username(registry, &basic).unwrap().as_deref(),
        Some("globaluser")
    );
    let token = settings(&[
        ("registry", registry),
        ("//different.registry/:_authToken", "deadbeef"),
        ("//my.custom.registry/here/:_authToken", "c0ffee"),
        ("//my.custom.registry/here/:token", "nope"),
    ]);
    assert_eq!(
        get_auth(registry, &token).unwrap().unwrap(),
        "Bearer deadbeef"
    );
    let encoded = settings(&[
        ("registry", registry),
        ("//different.registry:_auth", "deadbeef"),
        ("//different.registry/bar:_auth", "incorrect"),
        ("//my.custom.registry/here/:_auth", "c0ffee"),
    ]);
    assert_eq!(
        get_auth(&format!("{registry}/foo"), &encoded)
            .unwrap()
            .unwrap(),
        "Basic deadbeef"
    );
}

#[test]
fn json_post_selects_values_with_and_without_gzip() {
    use json_stream::Selector::{Any, Key};
    let (base, worker) = server(2);
    let cfg = settings(&[("registry", &base)]);
    let url = format!("{base}hello");
    let body = br#"{"items":[1,2],"ignored":3}"#;
    for gzip in [false, true] {
        let mut items = Vec::new();
        json_stream::post(
            &url,
            &cfg,
            || Ok(body.to_vec()),
            gzip,
            &[Key("items"), Any],
            |keys, value| items.push((keys.join("."), value)),
        )
        .unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0], ("items.0".to_owned(), json!(1)));
        assert_eq!(items[1], ("items.1".to_owned(), json!(2)));
    }
    for (req, gzip) in worker.join().unwrap().into_iter().zip([false, true]) {
        assert!(req.line.starts_with("POST /here/hello "));
        assert_eq!(req.headers["content-type"], "application/json");
        let encoding = req.headers.get("content-encoding").map(String::as_str);
        assert_eq!(encoding, gzip.then_some("gzip"));
        assert_eq!(req.body, body.as_slice());
    }
}

#[test]
fn default_registry_has_trailing_slash() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = config(tmp.path(), &[]);
    assert_eq!(cfg.get("registry"), Some("https://registry.npmjs.org/"));
}
