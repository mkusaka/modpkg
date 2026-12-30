//! Loopback ports of npm-registry-fetch v20.0.1 test/{errors,stream}.js.
use modpkg_config::Config;
use modpkg_npm_registry_fetch::{
    delete,
    errors::HttpError,
    get_for_spec, get_with_config,
    json_stream::{self, Selector},
    put_json,
};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    time::Duration,
};

fn serve(path: &str, reply: impl FnOnce(&mut TcpStream) + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}{path}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(8)))
            .unwrap();
        let mut stream = BufReader::new(&socket);
        let mut size = 0;
        for line in std::io::Read::by_ref(&mut stream).lines() {
            let line = line.unwrap();
            if line.is_empty() {
                break;
            }
            if let Some(len) = line.to_ascii_lowercase().strip_prefix("content-length: ") {
                size = len.parse().unwrap();
            }
        }
        std::io::Read::read_exact(&mut stream, &mut vec![0; size]).unwrap();
        reply(&mut socket)
    });
    url
}
fn response(
    path: &str,
    status: &'static str,
    challenge: &'static str,
    body: &'static str,
) -> String {
    serve(path, move |s| {
        let header = if challenge.is_empty() {
            String::new()
        } else {
            format!("WWW-Authenticate: {challenge}\r\n")
        };
        write!(
            s,
            "HTTP/1.1 {status}\r\n{header}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    })
}
fn details(err: &io::Error) -> &HttpError {
    err.get_ref().unwrap().downcast_ref::<HttpError>().unwrap()
}
fn get_error(raw: &str) -> io::Error {
    get_with_config(raw, &Config::default()).unwrap_err()
}
#[test]
fn generic_errors() {
    let u = response("/ohno/oops", "400 Bad Request", "", "failwhale!");
    let err = get_error(&u);
    let e = details(&err);
    assert_eq!(e.message(), format!("400 Bad Request - GET {u}"));
    assert_eq!(e.status, 400);
    assert_eq!(e.method, "GET");
    assert_eq!(e.code, "E400");
    assert_eq!(e.package.as_deref(), Some("oops"));
    assert_eq!(e.body, b"failwhale!");
}
#[test]
fn package_id() {
    for (path, spec, expected) in [
        ("/-/ohno/_rewrite/ohyeah/maybe", None, None),
        ("/ohno/_rewrite/ohyeah/maybe", None, Some("ohyeah")),
        (
            "/ohno/_rewrite/ohyeah",
            Some("foo@1.2.3"),
            Some("foo@1.2.3"),
        ),
        ("/@org%2fpkg", None, Some("@org/pkg")),
    ] {
        let u = response(path, "400 Bad Request", "", "failwhale!");
        let err = match spec {
            Some(spec) => get_for_spec(&u, &Config::default(), spec).unwrap_err(),
            None => get_error(&u),
        };
        assert_eq!(details(&err).package.as_deref(), expected);
    }
}
#[test]
fn json_errors() {
    for (path, status, body, detail) in [
        (
            "/ohno",
            "400 Bad Request",
            r#"{"error":"badarg"}"#,
            " - badarg",
        ),
        (
            "/needs2fa",
            "403 Forbidden",
            r#"{"message":"Please enable 2fa for your account"}"#,
            " - Please enable 2fa for your account",
        ),
        (
            "/weird",
            "400 Bad Request",
            r#"{"code":"WAT","detail":"something went wrong"}"#,
            r#" - {"code":"WAT","detail":"something went wrong"}"#,
        ),
        ("/empty", "400 Bad Request", "{}", ""),
    ] {
        let u = response(path, status, "", body);
        let err = get_error(&u);
        let e = details(&err);
        assert_eq!(e.message(), format!("{status} - GET {u}{detail}"));
        assert_eq!(e.code, format!("E{}", &status[..3]));
        assert_eq!(e.status.as_str(), &status[..3]);
        assert_eq!(e.method, "GET");
        assert_eq!(
            e.json().unwrap(),
            serde_json::from_str::<Value>(body).unwrap()
        );
    }
}
#[test]
fn authentication_challenges() {
    for (challenge, body, code) in [
        ("otp", r#"{"error":"needs an otp, please"}"#, "EOTP"),
        ("", r#"{"error":"needs a one-time password"}"#, "EOTP"),
        ("ipaddress", r#"{"error":"wrong IP"}"#, "EAUTHIP"),
        ("pattie-cake-protocol", r#"{"error":"Pat-a-cake"}"#, "E401"),
        ("Bearer, OTP", "", "EOTP"),
        ("OTP, IpAddress", "", "EAUTHIP"),
    ] {
        let u = response("/check", "401 Unauthorized", challenge, body);
        let err = get_error(&u);
        let e = details(&err);
        assert_eq!(e.code, code);
        assert_eq!(e.status, 401);
        if code == "E401" {
            assert!(
                e.json().unwrap()["error"]
                    .as_str()
                    .unwrap()
                    .contains("Pat-a-cake")
            );
        }
    }
}
#[test]
fn write_auth_errors_do_not_expose_response_or_request() {
    for method in ["PUT", "DELETE"] {
        let url = response(
            "/-/user/token/private-path",
            "401 Unauthorized",
            "otp",
            r#"{"error":"secret-response"}"#,
        );
        let c = Config::default();
        let err = if method == "PUT" {
            put_json(&url, &c, b"{}")
        } else {
            delete(&url, &c)
        }
        .unwrap_err();
        assert_eq!(details(&err).code, "EOTP");
        assert_eq!(details(&err).method, method);
        for output in [format!("{err}"), format!("{err:?}")] {
            assert!(!output.contains("private-path"));
            assert!(!output.contains("secret-response"));
        }
    }
}
fn select(body: &'static str, path: Option<&str>) -> Vec<Value> {
    let u = response("/hello", "200 OK", "", body);
    let mut values = vec![];
    json_stream::stream(&u, &Config::default(), path, |_, v| values.push(v)).unwrap();
    values
}
#[test]
fn keyed_values() {
    let data = select(r#"{"a":1,"b":2,"c":3,"something":null}"#, Some("$*"));
    assert_eq!(
        json!(data),
        json!([{"key":"a","value":1},{"key":"b","value":2},{"key":"c","value":3}])
    );
}
#[test]
fn nested_paths() {
    let data = select(
        r#"{"dogs":[{"name":"george","owner":{"name":"bob"}},{"name":"fred","owner":{"name":"alice"}},{"name":"jill","owner":{"name":"fred"}}]}"#,
        Some("dogs..name"),
    );
    assert_eq!(
        json!(data),
        json!(["george", "bob", "fred", "alice", "jill", "fred"])
    );
}
#[test]
fn path_variants() {
    assert_eq!(select(r#"{"a":1}"#, None), vec![json!({"a":1})]);
    assert!(select(r#"{"a":1}"#, Some("")).is_empty());
    assert!(select(r#"{"a":1,"b":2,"c":3}"#, Some("something-random")).is_empty());
    assert!(select("555", Some("*")).is_empty());
    // jsonparse only emits the root number after observing a delimiter.
    assert!(select("555", None).is_empty());
    assert_eq!(select("555\n", None), [json!(555)]);
    assert_eq!(select("[555]", Some("*")), [json!(555)]);
}
#[test]
fn array_selectors() {
    use Selector::*;
    let check = |input, path: &[Selector], expected: Value| {
        let u = response("/hello", "200 OK", "", input);
        let mut values = vec![];
        json_stream::select(&u, &Config::default(), path, |_, v| values.push(v)).unwrap();
        assert_eq!(json!(values), expected);
    };
    check(
        r#"{"a":{"b":{"c":1},"d":2}}"#,
        &[Test(|s| !s.is_empty()), Test(|s| !s.is_empty())],
        json!([{"c":1},2]),
    );
    check(r#"{"a":1}"#, &[Index(1)], json!([]));
    check(
        r#"{"a":{"b":1}}"#,
        &[Key("a"), EmitKey],
        json!([{"key":"b","value":1}]),
    );
    check(r#"{"a":{"b":1}}"#, &[Recursive, Key("a")], json!([{"b":1}]));
    check("[10,11]", &[Index(1)], json!([11]));
    check(
        r#"{"a":{"b":{"c":1},"d":2}}"#,
        &[Key("a"), Recursive, Undefined],
        json!([]),
    );
}
#[test]
fn streaming_arrives_before_end() {
    let (tx, rx) = std::sync::mpsc::channel();
    let raw = serve("/hello", move |s| {
        let body = r#"{"a":1,"b":2}"#;
        write!(
            s,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            &body[..7]
        )
        .unwrap();
        rx.recv_timeout(Duration::from_secs(8)).unwrap();
        s.write_all(&body.as_bytes()[7..]).unwrap();
    });
    let mut values = vec![];
    json_stream::stream(&raw, &Config::default(), Some("*"), |k, v| {
        if values.is_empty() {
            tx.send(()).unwrap();
        }
        values.push(json!([k, v]));
    })
    .unwrap();
    assert_eq!(json!(values), json!([[["a"], 1], [["b"], 2]]));
}
#[test]
fn no_replay_after_partial_stream() {
    let raw = response("/hello", "200 OK", "", r#"{"a":1,"b":"#);
    let mut values = vec![];
    let e = json_stream::stream(&raw, &Config::default(), Some("*"), |_, v| values.push(v))
        .unwrap_err();
    assert_eq!(values, vec![json!(1)]);
    assert!(e.to_string().contains("EJSONPARSE"));
}

#[test]
fn map_json() {
    for skip in [false, true] {
        let u = response("/hello", "200 OK", "", r#"{"a":1,"b":2,"c":3}"#);
        let mut values = vec![];
        json_stream::filter_map(
            &u,
            &Config::default(),
            Some("*"),
            |v, keys| (!skip).then(|| json!([keys[0], v])),
            |v| values.push(v),
        )
        .unwrap();
        assert_eq!(
            json!(values),
            if skip {
                json!([])
            } else {
                json!([["a", 1], ["b", 2], ["c", 3]])
            }
        );
    }
}
// npm/npm-registry-fetch v20.0.1 test/stream.js "fetch.json.stream
// opts.mapJSON", "that returns null" and "emitKey in path" together.
#[test]
fn map_json_precedes_key_wrapping_and_skips_nulls() {
    use Selector::{EmitKey, Key};
    let body = r#"{"rows":[0,false,2,null,{"x":false}]}"#;
    let url = response("/hello", "200 OK", "", body);
    let mut seen = Vec::new();
    let mut output = Vec::new();
    json_stream::map_json(
        &url,
        &Config::default(),
        &[Key("rows"), EmitKey],
        |value, keys| {
            seen.push(keys[1].clone());
            match value {
                Value::Bool(false) => json!(""),
                Value::Number(n) if n.as_u64() == Some(0) => json!(false),
                Value::Number(_) => Value::Null,
                other => other,
            }
        },
        |_, item| output.push(item),
    )
    .unwrap();
    assert_eq!(seen, ["0", "1", "2", "4"]);
    assert_eq!(
        json!(output),
        json!([
            {"value":false,"key":0},
            {"value":"","key":1},
            {"value":{"x":false},"key":4}
        ])
    );
}

// npm/npm-registry-fetch v20.0.1 lib/json-stream.js #onToken
// directly emits a truthy root when there is no selection path.
#[test]
fn map_json_skips_whole_documents_but_keeps_recursive_keys() {
    use Selector::{EmitKey, Key, Recursive};
    let body = r#"{"rows":[{"nested":{"x":false}}]}"#;
    let selected = [Key("rows"), EmitKey, Recursive, Key("x")];
    for path in [&[][..], &selected[..]] {
        let url = response("/hello", "200 OK", "", body);
        let mut output = Vec::new();
        json_stream::map_json(
            &url,
            &Config::default(),
            path,
            |value, keys| {
                assert_eq!(keys, ["rows", "0", "nested", "x"]);
                assert_eq!(value, false);
                json!(0)
            },
            |_, item| output.push(item),
        )
        .unwrap();
        if path.is_empty() {
            assert_eq!(output, [serde_json::from_str::<Value>(body).unwrap()]);
        } else {
            assert_eq!(output, [json!({"value":0,"key":"x"})]);
        }
    }
}

#[test]
fn streaming_auth_failure_emits_no_values() {
    let raw = response("/hello", "401 Unauthorized", "otp", r#"{"a":1}"#);
    let e = json_stream::stream(&raw, &Config::default(), Some("*"), |_, _| {
        panic!("error response should not emit")
    })
    .unwrap_err();
    assert_eq!(details(&e).code, "EOTP");
}

#[test]
fn exported_auth() {
    use modpkg_npm_registry_fetch::get_auth;
    assert!(
        get_auth("https://example.org/", &Config::default())
            .unwrap()
            .is_none()
    );
    assert!(get_auth("", &Config::default()).is_err());
}

#[test]
fn ignore_body_and_errors() {
    use modpkg_npm_registry_fetch::{GetOptions, get_with_options};
    let options = GetOptions {
        ignore_body: true,
        ..Default::default()
    };
    let c = Config::default();
    let u = response("/hello", "200 OK", "", r#"{"hello":"world"}"#);
    assert!(get_with_options(&u, &c, &options).unwrap().is_none());
    let u = serve("/bad", |s| {
        write!(
            s,
            "HTTP/1.1 400 Bad Request\r\nContent-Length: 200\r\nConnection: close\r\n\r\npartial"
        )
        .unwrap()
    });
    let err = get_with_options(&u, &c, &options).unwrap_err();
    assert_eq!(details(&err).code, "E400");
    assert!(details(&err).body.is_empty());
    let err = get_error(&response("/bad", "400 Bad Request", "", "ok"));
    assert_eq!(details(&err).body, b"ok");
    assert_eq!(details(&err).code, "E400");
}

#[test]
fn pre_aborted_get() {
    use modpkg_npm_registry_fetch::{GetOptions, get_with_options};
    let signal = std::sync::atomic::AtomicBool::new(true);
    let options = GetOptions {
        signal: Some(&signal),
        ..Default::default()
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let err = get_with_options(
        &format!("http://{}/hello", listener.local_addr().unwrap()),
        &Config::default(),
        &options,
    )
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert_eq!(err.to_string(), "AbortError");
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[test]
fn response_events() {
    use modpkg_npm_registry_fetch::{GetOptions, get_with_options};
    let logs = std::cell::RefCell::new(Vec::new());
    let record = |level: &str, title: &str, msg: &str| {
        logs.borrow_mut().push(format!("{level} {title} {msg}"))
    };
    let options = GetOptions {
        log: Some(&record),
        ..Default::default()
    };
    let u = serve("/foo/bar/baz", |s| {
        write!(s,"HTTP/1.1 200 OK\r\nnpm-notice: npm <3 u\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").unwrap()
    });
    assert_eq!(
        get_with_options(&u, &Config::default(), &options)
            .unwrap()
            .unwrap(),
        b"ok"
    );
    let bad = serve("/oops", |s| {
        write!(s,"HTTP/1.1 400 Bad Request\r\nx-fetch-attempts: 3\r\na: 1\r\nset-cookie: hidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap()
    });
    let err = get_with_options(&bad, &Config::default(), &options).unwrap_err();
    assert_eq!(details(&err).status, 400);
    assert_eq!(details(&err).headers["a"], "1");
    assert!(!details(&err).headers.contains_key("missing"));
    assert!(!format!("{err:?}").contains("hidden"));
    let logs = logs.borrow();
    assert_eq!(logs[0], "notice  npm <3 u");
    assert!(logs[1].starts_with(&format!("http fetch GET 200 {u} ")));
    assert!(logs[1].ends_with("ms"));
    assert!(logs[2].ends_with("attempt #3"));
    assert!(logs.iter().all(|s| !s.contains("hidden")));
}

#[test]
fn json_stream_error() {
    use json_stream::JsonStreamError;
    let e = JsonStreamError::new(io::Error::other("error"));
    assert_eq!(e.name(), "JSONStreamError");
    assert_eq!(e.to_string(), "error");
    let u = response("/hello", "200 OK", "", "not json");
    let err = json_stream::stream(&u, &Config::default(), Some("*"), |_, _| {
        panic!("unexpected item")
    })
    .unwrap_err();
    let parse = err
        .get_ref()
        .unwrap()
        .downcast_ref::<JsonStreamError>()
        .unwrap();
    assert_eq!(parse.name(), "JSONStreamError");
    assert!(parse.to_string().contains("line 1, column 2"));
    assert_eq!(
        parse.message(),
        r#"Unexpected "o" at position 1 in state STOP"#
    );
}

#[test]
fn stream_invalid_final_chunk() {
    use std::io::Read;
    let reader = (&b"n"[..]).chain(&b"ot a valid chunk"[..]);
    let error = json_stream::select_reader(reader, &[Selector::Any], |_, _| panic!()).unwrap_err();
    let parse = error
        .get_ref()
        .unwrap()
        .downcast_ref::<json_stream::JsonStreamError>()
        .unwrap();
    assert_eq!(parse.name(), "JSONStreamError");
    assert_eq!(
        parse.message(),
        r#"Unexpected "o" at position 1 in state STOP"#
    );
}

#[test]
fn stream_reader_failure() {
    struct Rejected;
    impl std::io::Read for Rejected {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("no body for you"))
        }
    }
    let error =
        json_stream::select_reader(Rejected, &[Selector::Any], |_, _| panic!()).unwrap_err();
    assert_eq!(error.to_string(), "no body for you");
    assert_eq!(error.kind(), std::io::ErrorKind::Other);
}

#[test]
fn report_auth_for_scoped_registry_only() {
    use modpkg_npm_registry_fetch::{GetOptions, get_with_options};
    use std::{cell::RefCell, collections::BTreeMap};
    let tmp = tempfile::tempdir().unwrap();
    let settings = BTreeMap::from([
        (
            "@scope:registry".into(),
            "https://some-scope-registry.com/".into(),
        ),
        (
            "//some-scope-registry.com/:_authToken".into(),
            "fixture-token".into(),
        ),
    ]);
    let cfg = Config::load_from(tmp.path(), &BTreeMap::new(), &settings, None).unwrap();
    let logs = RefCell::new(Vec::new());
    let record = |level: &str, heading: &str, message: &str| {
        if level == "warn" {
            logs.borrow_mut()
                .push((heading.to_string(), message.to_string()));
        }
    };
    let opts = GetOptions {
        spec: Some("@scope/foo"),
        log: Some(&record),
        ..Default::default()
    };
    let raw = response("/?query=hidden", "400 Bad Request", "", "ok");
    let err = get_with_options(&raw, &cfg, &opts).unwrap_err();
    assert_eq!(
        err.get_ref()
            .unwrap()
            .downcast_ref::<HttpError>()
            .unwrap()
            .code,
        "E400"
    );
    let url = raw.split_once('?').unwrap().0;
    assert_eq!(
        *logs.borrow(),
        vec![(
            "registry".to_owned(),
            format!(
                "No auth for URI, but auth present for scoped registry.\n\nURI: {url}\nScoped Registry Key: //some-scope-registry.com/\n\nMore info here: https://github.com/npm/cli/wiki/No-auth-for-URI,-but-auth-present-for-scoped-registry"
            )
        )]
    );
}

// npm-registry-fetch/test/cache.js. The loopback server explicitly marks
// its JSON as fresh. npm 12 revalidates when no freshness header is present.
#[test]
fn cache_public_get() {
    use modpkg_npm_registry_fetch::metadata::{index_packument, packument};
    use std::collections::BTreeMap;
    let url = serve("/normal", |socket| {
        let body = r#"{"obj":"value"}"#;
        write!(socket,"HTTP/1.1 200 OK\r\nCache-Control: public, max-age=300\r\nVary: Accept-Encoding\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
    });
    let tmp = tempfile::tempdir().unwrap();
    let config = |flag: Option<&str>| {
        let mut opts = BTreeMap::from([
            (
                "cache".to_owned(),
                tmp.path().join("cache").display().to_string(),
            ),
            ("fetch-retries".to_owned(), "0".to_owned()),
            ("fetch-timeout".to_owned(), "2000".to_owned()),
        ]);
        if let Some(flag) = flag {
            opts.insert(flag.to_owned(), "true".to_owned());
        }
        Config::load_from(tmp.path(), &BTreeMap::new(), &opts, None).unwrap()
    };
    let first = config(None);
    assert_eq!(packument(&url, &first).unwrap(), json!({"obj":"value"}));
    assert!(first.cache().is_dir());
    assert_eq!(
        packument(&url, &config(None)).unwrap(),
        json!({"obj":"value"})
    );
    index_packument(&url, &first).unwrap();
    assert_eq!(
        packument(&url, &config(Some("offline"))).unwrap(),
        json!({"obj":"value"})
    );
    assert!(packument(&url, &config(Some("prefer-online"))).is_err());
}

#[test]
fn stream_ends_before_first_member() {
    for body in ["{", "[", " \t{\n "] {
        let raw = response("/hello", "200 OK", "", body);
        let mut values = Vec::new();
        json_stream::stream(&raw, &Config::default(), Some("*"), |_, value| {
            values.push(value);
        })
        .unwrap();
        assert!(values.is_empty());
        let result = json_stream::select_reader(body.as_bytes(), &[], |_, _| panic!());
        assert!(result.is_err());
    }
    for body in [r#"{"a":"#, "[1,", r#"{"x"#] {
        let input = body.as_bytes();
        let result = json_stream::select_reader(input, &[Selector::Any], |_, _| {});
        assert!(result.is_err());
    }
}

#[test]
fn rejected_post_body() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/hello", listener.local_addr().unwrap());
    let error = json_stream::post(
        &url,
        &Config::default(),
        || Err(io::Error::other("no body for you")),
        true,
        &[Selector::Any],
        |_, _| panic!("unexpected item"),
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "no body for you");
    let kind = listener.accept().unwrap_err().kind();
    assert_eq!(kind, io::ErrorKind::WouldBlock);
}
