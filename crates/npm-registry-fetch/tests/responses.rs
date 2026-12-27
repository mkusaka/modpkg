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
#[test]
fn streaming_auth_failure_emits_no_values() {
    let raw = response("/hello", "401 Unauthorized", "otp", r#"{"a":1}"#);
    let e = json_stream::stream(&raw, &Config::default(), Some("*"), |_, _| {
        panic!("error response should not emit")
    })
    .unwrap_err();
    assert_eq!(details(&e).code, "EOTP");
}
