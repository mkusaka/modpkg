//! npm/cli test/lib/commands/profile.js translated with disposable loopback responses.
#[path = "support/registry.rs"]
mod registry;
use serde_json::{Value, json};
use std::{net::TcpListener, process::Command};

fn fixture() -> Value {
    json!({"tfa":{"pending":false,"mode":"auth-and-writes"},"name":"foo","email":"foo@github.com",
 "email_verified":true,"created":"2015-02-26T01:26:37.384Z","updated":"2020-08-12T16:19:35.326Z","cidr_whitelist":null,
 "fullname":"Foo Bar","homepage":"https://github.com","github":"https://github.com/npm"})
}

fn invoke(args: &[&str], responses: Vec<Value>, ok: bool) -> (String, Vec<(String, Value)>) {
    let d = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = registry::serve(
        listener,
        responses.into_iter().map(|v| ("200 OK", v)).collect(),
    );
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(d.path())
        .env("HOME", d.path())
        .env("USERPROFILE", d.path())
        .env("NO_PROXY", "*")
        .args(["profile", "--registry", &url])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?} {out:?}");
    let requests = server.join().unwrap();
    if let Some(first) = requests.first() {
        assert_eq!(first.0, "GET /-/npm/v1/user");
    }
    (
        String::from_utf8(if ok { out.stdout } else { out.stderr })
            .unwrap()
            .replace("\r\n", "\n"),
        requests,
    )
}
const TABLE: &str = "name: foo\nemail: foo@github.com (verified)\ntwo-factor auth: auth-and-writes\nfullname: Foo Bar\nhomepage: https://github.com\ngithub: https://github.com/npm\ncreated: 2015-02-26T01:26:37.384Z\nupdated: 2020-08-12T16:19:35.326Z\n";
#[test]
fn profile_table() {
    let mut user = fixture();
    assert_eq!(invoke(&["get"], vec![user.clone()], true).0, TABLE);
    assert_eq!(
        invoke(&["get", "--parseable"], vec![user.clone()], true).0,
        "tfa\tauth-and-writes\nname\tfoo\nemail\tfoo@github.com\nemail_verified\ttrue\ncreated\t2015-02-26T01:26:37.384Z\nupdated\t2020-08-12T16:19:35.326Z\nfullname\tFoo Bar\nhomepage\thttps://github.com\ngithub\thttps://github.com/npm\n"
    );
    user["tfa"] = Value::Null;
    assert_eq!(
        invoke(&["get"], vec![user], true).0,
        TABLE.replace("auth-and-writes", "disabled")
    );
    let mut user = fixture();
    user["email_verified"] = false.into();
    assert_eq!(
        invoke(&["get"], vec![user], true).0,
        TABLE.replace(" (verified)", "(unverified)")
    );
    let mut user = fixture();
    user["cidr_whitelist"] = json!(["192.168.1.1"]);
    assert_eq!(
        invoke(&["get"], vec![user], true).0,
        format!("{TABLE}cidr_whitelist: 192.168.1.1\n")
    );
}
#[test]
fn json_ignores_field_selection() {
    for args in [
        vec!["get", "--json"],
        vec!["get", "name", "--json"],
        vec!["get", "name", "email", "github", "--json"],
    ] {
        let mut expected = fixture();
        let out = invoke(&args, vec![expected.clone()], true).0;
        expected
            .as_object_mut()
            .unwrap()
            .shift_remove("cidr_whitelist");
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), expected);
    }
}
#[test]
fn selected_fields() {
    for mut args in [
        vec!["get", "name"],
        vec!["get", "name", "email", "github"],
        vec!["get", "name,email,github"],
    ] {
        let expected = if args[1] == "name" && args.len() == 2 {
            "foo\n"
        } else {
            "foo\tfoo@github.com (verified)\thttps://github.com/npm\n"
        };
        assert_eq!(invoke(&args, vec![fixture()], true).0, expected);
        args.push("--parseable");
        assert_eq!(invoke(&args, vec![fixture()], true).0, expected);
    }
}
#[test]
fn invalid_options_rejected_before_fetch() {
    for (args, expected) in [
        (vec![], "EUSAGE"),
        (vec!["asfd"], "Unknown profile command: asfd"),
        (vec!["set"], "profile set <prop> <value>"),
        (vec!["set", "email"], "profile set <prop> <value>"),
        (
            vec!["set", "password", "never-display"],
            "Do not include your current or new passwords on the command line.",
        ),
        (
            vec!["set", "name", "foo"],
            "\"name\" is not a property we can set.",
        ),
        (
            vec!["enable-2fa", "foo", "bar"],
            "profile enable-2fa [auth-and-writes|auth-only]",
        ),
        (
            vec!["enable-2fa", "foo"],
            "Invalid two-factor authentication mode \"foo\"",
        ),
        (
            vec!["enable-2fa", "auth-only", "--json"],
            "Enabling two-factor authentication is an interactive operation and JSON output mode is not available",
        ),
        (
            vec!["enable-2fa", "auth-only", "--parseable"],
            "Enabling two-factor authentication is an interactive operation and parseable output mode is not available",
        ),
        (vec!["set", "email", "foo", "--dry-run"], "dry-run"),
        (vec!["set", "email", "foo", "--offline"], "ENOTCACHED"),
    ] {
        let (err, _) = invoke(&args, vec![], false);
        assert!(err.contains(expected), "{args:?} {err}");
        assert!(!err.contains("never-display"));
    }
}
#[test]
fn write_profile() {
    for (args, prop, value, text) in [
        (
            vec!["set", "fullname", "Lorem Ipsum"],
            "fullname",
            "Lorem Ipsum",
            "Set fullname to Lorem Ipsum\n",
        ),
        (
            vec!["set", "fullname", "Lorem Ipsum", "--json"],
            "fullname",
            "Lorem Ipsum",
            "",
        ),
        (
            vec!["set", "fullname", "Lorem Ipsum", "--parseable"],
            "fullname",
            "Lorem Ipsum",
            "fullname\tLorem Ipsum\n",
        ),
        (
            vec!["set", "fullname", "Lorem", "Ipsum", "--parseable"],
            "fullname",
            "Lorem Ipsum",
            "fullname\tLorem Ipsum\n",
        ),
        (
            vec!["set", "email", "foo@npmjs.com"],
            "email",
            "foo@npmjs.com",
            "Set email to foo@npmjs.com\n",
        ),
        (
            vec!["set", "homepage", ""],
            "homepage",
            "",
            "Set homepage\n",
        ),
    ] {
        let mut user = fixture();
        user["password"] = "never-display".into();
        user["token"] = "never-display".into();
        let mut response = user.clone();
        response[prop] = if value.is_empty() {
            Value::Null
        } else {
            value.into()
        };
        let (out, req) = invoke(&args, vec![user, response.clone()], true);
        assert_eq!(req[1].0, "POST /-/npm/v1/user");
        // profile.js:287 checks the submitted field in all three output modes.
        if prop == "fullname" {
            assert_eq!(req[1].1["fullname"], "Lorem Ipsum");
        }
        response
            .as_object_mut()
            .unwrap()
            .retain(|k, _| matches!(k.as_str(), "fullname" | "homepage" | "email" | "github"));
        assert_eq!(req[1].1, response);
        if text.is_empty() {
            assert_eq!(
                serde_json::from_str::<Value>(&out).unwrap(),
                json!({(prop):value})
            );
        } else {
            assert_eq!(out, text);
        }
    }
}
#[test]
fn profile_completion() {
    let d = tempfile::tempdir().unwrap();
    for (cmd, expected) in [
        ("", "enable-2fa\ndisable-2fa\nget\nset\n"),
        ("enable-2fa", "auth-and-writes\nauth-only\n"),
        ("enable-tfa", "auth-and-writes\nauth-only\n"),
        ("disable-2fa", ""),
        ("disable-tfa", ""),
        ("get", ""),
        ("set", ""),
        ("asdf", "asdf not recognized"),
    ] {
        let mut c = Command::new(env!("CARGO_BIN_EXE_mod"));
        c.current_dir(d.path())
            .args(["completion", "--", "mod", "profile"]);
        if !cmd.is_empty() {
            c.arg(cmd);
        }
        let out = c
            .env("COMP_CWORD", if cmd.is_empty() { "2" } else { "3" })
            .output()
            .unwrap();
        assert_eq!(out.status.success(), cmd != "asdf", "{out:?}");
        if cmd == "asdf" {
            assert!(String::from_utf8(out.stderr).unwrap().contains(expected));
        } else {
            assert_eq!(
                String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
                expected
            );
        }
    }
}
