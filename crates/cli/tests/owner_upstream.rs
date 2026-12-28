//! npm/cli test/lib/commands/owner.js with isolated mock registry prefixes.
#[path = "support/registry.rs"]
mod registry;
use serde_json::{Value, json};
use std::{fs, net::TcpListener, path::Path, process::Command};
const PKG: &str = "@npmcli/test-package";
const PATH: &str = "@npmcli%2ftest-package";
const MEMBER: &str = "workspace-a";
const LIST: &str = "test-user-a <test-user-a@npmjs.org>\ntest-user-b <test-user-b@npmjs.org>\n";
fn owners() -> Value {
    json!([{"name":"test-user-a","email":"test-user-a@npmjs.org"},{"name":"test-user-b","email":"test-user-b@npmjs.org"}])
}
fn pack(name: &str) -> Value {
    json!({"_id":name,"_rev":"1-a","name":name,"maintainers":owners(),"versions":{"1.0.0":{"name":name,"version":"1.0.0"}}})
}
fn project() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::write(
        d.path().join("package.json"),
        json!({"name":PKG,"version":"1.2.3-test","workspaces":[MEMBER,"workspace-b"]}).to_string(),
    )
    .unwrap();
    for name in [MEMBER, "workspace-b"] {
        let path = d.path().join(name);
        fs::create_dir(&path).unwrap();
        fs::write(
            path.join("package.json"),
            json!({"name":name,"version":"1.2.3-a"}).to_string(),
        )
        .unwrap();
    }
    d
}
type Reply = (&'static str, Value);
fn ok(data: Value) -> Reply {
    ("200 OK", data)
}
fn invoke(
    dir: &Path,
    args: &[&str],
    replies: Vec<Reply>,
    success: bool,
) -> (String, String, Vec<(String, Value)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = registry::serve(listener, replies);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    let mut args = args.to_vec();
    if args.last() == Some(&"scoped") {
        args.pop();
        fs::write(
            dir.join(".npmrc"),
            format!("@npmcli:registry={url}scoped/\n"),
        )
        .unwrap();
    }
    let output = cmd
        .current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("npm_config_cache", dir.join("cache"))
        .env("npm_config_loglevel", "info")
        .env("NO_PROXY", "*")
        .args(["owner", "--registry", &url, "--fetch-retries=0"])
        .args(&args)
        .output()
        .unwrap();
    assert_eq!(output.status.success(), success, "{args:?}: {output:?}");
    let text = |v| String::from_utf8(v).unwrap().replace("\r\n", "\n");
    (
        text(output.stdout),
        text(output.stderr),
        server.join().unwrap(),
    )
}
#[test]
fn missing_arguments() {
    let d = tempfile::tempdir().unwrap();
    for args in [
        vec![],
        vec!["ls"],
        vec!["ls", "--global"],
        vec!["add"],
        vec!["add", "foo"],
        vec!["add", "foo", "--global"],
        vec!["rm"],
        vec!["rm", "foo"],
        vec!["rm", "foo", "--global"],
    ] {
        let (_, err, _) = invoke(d.path(), &args, vec![], false);
        assert!(err.contains("EUSAGE"), "{args:?} {err}");
    }
    fs::write(d.path().join("package.json"), r#"{"hello":"world"}"#).unwrap();
    assert!(
        invoke(d.path(), &["ls"], vec![], false)
            .1
            .contains("EUSAGE")
    );
    let d = project();
    assert!(
        invoke(d.path(), &["-w", MEMBER], vec![], false)
            .1
            .contains("EUSAGE")
    );
}
#[test]
fn owner_list() {
    let d = project();
    let member = d.path().join(MEMBER);
    for (dir, args, name, path) in [
        (d.path(), vec!["ls"], PKG, PATH),
        (d.path(), vec!["ls", PKG], PKG, PATH),
        (&member, vec!["ls"], MEMBER, MEMBER),
        (d.path(), vec!["ls", "-w", MEMBER], MEMBER, MEMBER),
        (&member, vec!["ls", PKG], PKG, PATH),
        (d.path(), vec!["ls", PKG, "-w", MEMBER], PKG, PATH),
    ] {
        let (out, _, req) = invoke(dir, &args, vec![ok(pack(name))], true);
        assert_eq!(out, LIST);
        assert_eq!(req[0].0, format!("GET /{path}"));
    }
    let mut doc = pack(PKG);
    doc.as_object_mut().unwrap().shift_remove("maintainers");
    assert_eq!(
        invoke(d.path(), &["ls", PKG], vec![ok(doc)], true).0,
        "no admin found\n"
    );
}
#[test]
fn registry_errors() {
    let d = project();
    let missing = ("404 Not Found", json!({}));
    let (_, err, _) = invoke(d.path(), &["ls"], vec![missing.clone()], false);
    assert!(
        err.contains("owner ls Couldn't get owner data @npmcli/test-package"),
        "{err}"
    );
    let (_, err, _) = invoke(d.path(), &["add", "foo", PKG], vec![missing.clone()], false);
    assert!(
        err.contains("owner mutate Error getting user data for foo"),
        "{err}"
    );
    let (_, err, _) = invoke(
        d.path(),
        &["add", "foo", PKG],
        vec![ok(json!({"name":"foo"})), ok(pack(PKG)), missing],
        false,
    );
    assert!(err.contains("EOWNERMUTATE"), "{err}");
}
#[test]
fn maintainers_payload() {
    for add in [true, false] {
        let d = project();
        let member = d.path().join(MEMBER);
        let user = if add { "foo" } else { "test-user-a" };
        let cmd = if add { "add" } else { "rm" };
        for (dir, args, name, path, empty) in [
            (d.path(), vec![cmd, user, PKG], PKG, PATH, false),
            (d.path(), vec![cmd, user], PKG, PATH, false),
            (&member, vec![cmd, user], MEMBER, MEMBER, false),
            (
                d.path(),
                vec![cmd, user, "--workspace", MEMBER],
                MEMBER,
                MEMBER,
                false,
            ),
            (d.path(), vec![cmd, user, PKG], PKG, PATH, true),
        ] {
            if empty && !add {
                continue;
            }
            let mut doc = pack(name);
            let mut expected = owners();
            if empty {
                doc.as_object_mut().unwrap().shift_remove("maintainers");
                expected = json!([]);
            }
            if add {
                expected
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"name":user,"email":""}));
            } else {
                expected.as_array_mut().unwrap().remove(0);
            }
            let person = json!({"name":user,"email":"","extra":"not-for-update"});
            let (out, _, req) = invoke(dir, &args, vec![ok(person), ok(doc), ok(json!({}))], true);
            assert_eq!(req[0].0, format!("GET /-/user/org.couchdb.user:{user}"));
            assert_eq!(req[1].0, format!("GET /{path}"));
            assert_eq!(req[2].0, format!("PUT /{path}/-rev/1-a"));
            assert_eq!(
                req[2].1,
                json!({"_id":name,"_rev":"1-a","maintainers":expected})
            );
            assert_eq!(
                out,
                format!("{} {user} ({name})\n", if add { "+" } else { "-" })
            );
        }
    }
}
#[test]
fn scoped_registry_user_lookup() {
    for add in [true, false] {
        let d = project();
        let user = json!({"name":"requested-user","email":"requested@example.com"});
        let mut replies = vec![ok(user.clone()), ok(pack(PKG))];
        if add {
            replies.push(ok(json!({})))
        }
        let (out, log, req) = invoke(
            d.path(),
            &[
                if add { "add" } else { "rm" },
                "requested-user",
                PKG,
                "scoped",
            ],
            replies,
            true,
        );
        assert_eq!(
            req[0].0,
            "GET /scoped/-/user/org.couchdb.user:requested-user"
        );
        assert_eq!(req[1].0, format!("GET /scoped/{PATH}"));
        if add {
            let mut expected = owners();
            expected.as_array_mut().unwrap().push(user);
            assert_eq!(req[2].0, format!("PUT /scoped/{PATH}/-rev/1-a"));
            assert_eq!(
                req[2].1,
                json!({"_id":PKG,"_rev":"1-a","maintainers":expected})
            );
            assert_eq!(out, format!("+ requested-user ({PKG})\n"));
        } else {
            assert_eq!(out, "");
            assert!(log.contains("Not a package owner: requested-user"), "{log}");
        }
    }
}
#[test]
fn no_changes() {
    let d = project();
    for (action, user, msg) in [
        (
            "add",
            "test-user-a",
            "Already a package owner: test-user-a <test-user-a@npmjs.org>",
        ),
        ("rm", "foo", "Not a package owner: foo"),
    ] {
        let (out, err, _) = invoke(
            d.path(),
            &[action, user, PKG],
            vec![ok(json!({"name":user})), ok(pack(PKG))],
            true,
        );
        assert_eq!(out, "");
        assert!(err.contains(msg), "{err}");
    }
    let mut doc = pack(PKG);
    doc["maintainers"].as_array_mut().unwrap().pop();
    let (_, err, _) = invoke(
        d.path(),
        &["rm", "test-user-a"],
        vec![ok(owners()[0].clone()), ok(doc)],
        false,
    );
    assert!(
        err.contains("EOWNERRM: Cannot remove all owners of a package. Add someone else first."),
        "{err}"
    );
}
fn complete(dir: &Path, words: &[&str], global: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("npm_config_cache", dir.join("cache"))
        .env("npm_config_global", global.to_string())
        .env("COMP_CWORD", (words.len() + 1).to_string())
        .args(["completion", "--", "mod"])
        .args(words)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n")
}
#[test]
fn basic_completion() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(complete(dir.path(), &["owner"], false), "add\nrm\nls\n");
    for words in [
        vec!["foo"],
        vec!["owner", "add"],
        vec!["owner", "ls"],
        vec!["owner", "rm", "foo"],
        vec!["owner", "rm"],
    ] {
        assert_eq!(complete(dir.path(), &words, false), "");
    }
}
#[test]
fn cached_owner_completion() {
    for present in [true, false] {
        let d = project();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        fs::write(d.path().join(".npmrc"), format!("registry={url}\n")).unwrap();
        let mut doc = pack(PKG);
        if !present {
            doc["maintainers"] = json!([]);
        }
        let server = registry::serve(listener, vec![ok(doc)]);
        let status = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(d.path())
            .env("HOME", d.path())
            .env("USERPROFILE", d.path())
            .env("NO_PROXY", "*")
            .env("npm_config_cache", d.path().join("cache"))
            .args(["owner", "ls", "--registry", &url])
            .output()
            .unwrap();
        assert!(status.status.success(), "{status:?}");
        assert_eq!(server.join().unwrap()[0].0, format!("GET /{PATH}"));
        assert_eq!(
            complete(d.path(), &["owner", "rm"], false),
            if present {
                "test-user-a\ntest-user-b\n"
            } else {
                ""
            }
        );
        assert_eq!(complete(d.path(), &["owner", "rm"], true), "");
    }
}

#[test]
fn missing_action_operands_return_the_command_reference_before_fetch() {
    let d = tempfile::tempdir().unwrap();
    let (out, err, requests) = invoke(d.path(), &["add", "--silent", "--json"], vec![], false);
    assert!(err.is_empty(), "{err}");
    assert!(requests.is_empty());
    let result: Value = serde_json::from_str(&out).unwrap();
    let error = &result["error"];
    assert_eq!(error["code"], "EUSAGE");
    assert_eq!(error["detail"], "");
    let summary = error["summary"].as_str().unwrap();
    assert!(summary.starts_with("Manage package owners\n\n"));
    assert!(summary.contains("\nUsage:\nmod owner add "));
    assert!(summary.ends_with("Run \"mod help owner\" for more info"));
}
