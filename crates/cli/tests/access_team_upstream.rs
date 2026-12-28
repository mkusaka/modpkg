//! Translations of npm/cli test/lib/commands/{access,team}.js.
#[path = "support/registry.rs"]
mod registry;
use serde_json::{Value, json};
use std::{fs, net::TcpListener, path::Path, process::Command};

const PKG: &str = "@npmcli/test-package";
const TEAM: &str = "@npm:test-team";
const CHANGE: &str = "POST /-/package/@npmcli%2ftest-package/access";
const VISIBILITY: &str = "GET /-/package/@npmcli%2ftest-package/visibility";

fn invoke(dir: &Path, args: &[&str], data: Vec<Value>, ok: bool) -> (String, Vec<(String, Value)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    let server = registry::serve(listener, data.into_iter().map(|v| ("200 OK", v)).collect());
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("NO_PROXY", "*")
        .args(args)
        .args(["--registry", &base, "--fetch-retries=0"])
        .output()
        .unwrap();
    assert_eq!(output.status.success(), ok, "{args:?}: {output:?}");
    (
        String::from_utf8(if ok { output.stdout } else { output.stderr })
            .unwrap()
            .replace("\r\n", "\n"),
        server.join().unwrap(),
    )
}
fn run(args: &[&str], data: Vec<Value>) -> (String, Vec<(String, Value)>) {
    let d = tempfile::tempdir().unwrap();
    invoke(d.path(), args, data, true)
}
fn complete(words: &[&str], expected: &str, ok: bool) {
    let d = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(d.path())
        .args(["completion", "--", "mod"])
        .args(words)
        .env("COMP_CWORD", (words.len() + 1).to_string())
        .output()
        .unwrap();
    assert_eq!(output.status.success(), ok, "{words:?}: {output:?}");
    if ok {
        assert_eq!(
            String::from_utf8(output.stdout)
                .unwrap()
                .replace("\r\n", "\n"),
            expected
        );
    } else {
        assert!(String::from_utf8(output.stderr).unwrap().contains(expected));
    }
}
#[test]
fn team_completion() {
    complete(&["team"], "create\ndestroy\nadd\nrm\nls\n", true);
    for sub in ["create", "destroy", "add", "rm", "ls"] {
        complete(&["team", sub], "", true);
    }
    complete(
        &["team", "missing-subcommand"],
        "missing-subcommand not recognized",
        false,
    );
}
#[test]
fn team_usage() {
    let d = tempfile::tempdir().unwrap();
    let (err, _) = invoke(d.path(), &["team"], vec![], false);
    assert!(err.contains("EUSAGE") && err.contains("mod team"));
}
#[test]
fn team_mutation_formats() {
    for (args, route, body, human, parseable, result) in [
        (
            vec!["team", "add", "@npmcli:developers", "foo"],
            "PUT /-/team/npmcli/developers/user",
            json!({"user":"foo"}),
            "foo added to @npmcli:developers\n",
            "foo\tnpmcli:developers\tadded\n",
            json!({"added":true,"team":"npmcli:developers","user":"foo"}),
        ),
        (
            vec!["team", "create", "@npmcli:newteam"],
            "PUT /-/org/npmcli/team",
            json!({"name":"newteam"}),
            "+@npmcli:newteam\n",
            "npmcli:newteam\tcreated\n",
            json!({"created":true,"team":"npmcli:newteam"}),
        ),
        (
            vec!["team", "destroy", "@npmcli:newteam"],
            "DELETE /-/team/npmcli/newteam",
            Value::Null,
            "-@npmcli:newteam\n",
            "npmcli:newteam\tdeleted\n",
            json!({"deleted":true,"team":"npmcli:newteam"}),
        ),
        (
            vec!["team", "rm", "@npmcli:newteam", "foo"],
            "DELETE /-/team/npmcli/newteam/user",
            json!({"user":"foo"}),
            "foo removed from @npmcli:newteam\n",
            "foo\tnpmcli:newteam\tremoved\n",
            json!({"removed":true,"team":"npmcli:newteam","user":"foo"}),
        ),
    ] {
        for (flag, expected) in [
            ("", human),
            ("--parseable", parseable),
            ("--json", ""),
            ("--silent", ""),
        ] {
            let mut args = args.clone();
            if !flag.is_empty() {
                args.push(flag);
            }
            let (output, req) = run(&args, vec![json!({})]);
            assert_eq!(req[0].0, route);
            assert_eq!(req[0].1, body);
            if flag == "--json" {
                assert_eq!(serde_json::from_str::<Value>(&output).unwrap(), result);
            } else {
                assert_eq!(output, expected);
            }
        }
    }
}
#[test]
fn team_list_formats() {
    for (entity, route, kind, data, human, plain, one) in [
        (
            "@npmcli",
            "GET /-/org/npmcli/team?format=cli",
            "team",
            json!(["npmcli:developers", "npmcli:designers", "npmcli:product"]),
            "@npmcli has 3 teams:\n@npmcli:designers\n@npmcli:developers\n@npmcli:product\n",
            "npmcli:designers\nnpmcli:developers\nnpmcli:product\n",
            "npmcli:developers",
        ),
        (
            "@npmcli:developers",
            "GET /-/team/npmcli/developers/user?format=cli",
            "user",
            json!(["nlf", "ruyadorno", "darcyclarke", "isaacs"]),
            "@npmcli:developers has 4 users:\ndarcyclarke\nisaacs\nnlf\nruyadorno\n",
            "darcyclarke\nisaacs\nnlf\nruyadorno\n",
            "foo",
        ),
    ] {
        for (flag, expected) in [
            ("", human),
            ("--parseable", plain),
            ("--json", ""),
            ("--silent", ""),
        ] {
            let mut args = vec!["team", "ls", entity];
            if !flag.is_empty() {
                args.push(flag);
            }
            let (output, req) = run(&args, vec![data.clone()]);
            assert_eq!(req[0].0, route);
            if flag == "--json" {
                assert_eq!(
                    serde_json::from_str::<Vec<String>>(&output).unwrap(),
                    plain.lines().collect::<Vec<_>>()
                );
            } else {
                assert_eq!(output, expected);
            }
        }
        let args = ["team", "ls", entity];
        assert_eq!(
            run(&args, vec![json!([])]).0,
            format!("{entity} has 0 {kind}s\n")
        );
        let prefix = if kind == "team" { "@" } else { "" };
        assert_eq!(
            run(&args, vec![json!([one])]).0,
            format!("{entity} has 1 {kind}:\n{prefix}{one}\n")
        );
    }
}
#[test]
fn access_completion() {
    complete(&["access"], "get\ngrant\nlist\nrevoke\nset\n", true);
    for sub in ["list", "ls"] {
        complete(&["access", sub], "packages\ncollaborators\n", true);
    }
    complete(&["access", "get"], "status\n", true);
    complete(
        &["access", "set"],
        "status=public\nstatus=private\nmfa=none\nmfa=publish\nmfa=automation\n2fa=none\n2fa=publish\n2fa=automation\n",
        true,
    );
    complete(&["access", "grant"], "read-only\nread-write\n", true);
    complete(&["access", "revoke"], "", true);
    complete(&["access", "grant", ""], "", true);
    complete(&["access", "foobar"], "foobar not recognized", false);
}
#[test]
fn access_usage_is_reported_before_an_invalid_request_can_be_sent() {
    let d = tempfile::tempdir().unwrap();
    for (args, message) in [
        (
            &["access", "ls", "packages", "@example", "b"][..],
            "ls is not a valid access command",
        ),
        (
            &["access", "grant", "invalid"],
            "grant must be either `read-only` or `read-write`",
        ),
        (
            &["access", "grant", "read-only"],
            "`<scope:team>` argument is required",
        ),
        (
            &["access", "set", "status=public", "npm"],
            "This command is only available for scoped packages.",
        ),
    ] {
        let (err, requests) = invoke(d.path(), args, vec![], false);
        assert!(requests.is_empty());
        assert!(err.contains(message), "{err}");
        assert!(
            err.contains("mod error Usage:\nmod error mod access list packages "),
            "{err}"
        );
    }
}

#[test]
fn access_invalid_arguments() {
    let d = tempfile::tempdir().unwrap();
    for args in [
        vec![],
        vec!["blerg"],
        vec!["get"],
        vec!["list", "blerg"],
        vec!["grant", "other"],
        vec!["grant", "read-only"],
        vec!["list", "other"],
        vec!["get", "other"],
        vec!["set", "status=invalid", PKG],
        vec!["set", "status=public", "npm"],
        vec!["set", "mfa=invalid"],
        vec!["set", "2fa=invalid"],
        vec!["set", "2fa=publish", PKG, "--dry-run=unknown"],
    ] {
        let mut cmd = vec!["access"];
        cmd.extend(args);
        let (err, _) = invoke(d.path(), &cmd, vec![], false);
        assert!(err.contains("EUSAGE"), "{cmd:?} {err}");
    }
}
#[test]
fn permissions() {
    let (out, req) = run(
        &["access", "grant", "read-only", TEAM, PKG],
        vec![json!({})],
    );
    assert!(out.is_empty());
    assert_eq!(
        req[0],
        (
            "PUT /-/team/npm/test-team/package".into(),
            json!({"package":PKG,"permissions":"read-only"})
        )
    );
    let (out, req) = run(&["access", "revoke", TEAM, PKG], vec![json!({})]);
    assert!(out.is_empty());
    assert_eq!(
        req[0],
        (
            "DELETE /-/team/npm/test-team/package".into(),
            json!({"package":PKG})
        )
    );
}
#[test]
fn packages_and_collaborators() {
    let packages = json!({(PKG):"read","@npmcli/other-package":"write"});
    let (out, req) = run(
        &["access", "list", "packages", TEAM],
        vec![packages.clone()],
    );
    assert_eq!(req[0].0, "GET /-/team/npm/test-team/package");
    assert_eq!(
        out,
        "@npmcli/other-package: read-write\n@npmcli/test-package: read-only\n"
    );
    let (out, _) = run(
        &["access", "list", "packages", TEAM, "--json"],
        vec![packages],
    );
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap(),
        json!({(PKG):"read-only","@npmcli/other-package":"read-write"})
    );
    let collaborators = json!({"npm":"write","github":"read"});
    let (out, req) = run(
        &["access", "list", "collaborators", PKG],
        vec![collaborators.clone()],
    );
    assert_eq!(
        req[0].0,
        "GET /-/package/@npmcli%2ftest-package/collaborators"
    );
    assert_eq!(out, "github: read-only\nnpm: read-write\n");
    assert_eq!(
        run(
            &["access", "list", "collaborators", PKG, "npm"],
            vec![collaborators]
        )
        .0,
        "npm: read-write\n"
    );
}
#[test]
fn visibility() {
    let public = json!({"public":true});
    let (out, req) = run(&["access", "get", "status", PKG], vec![public.clone()]);
    assert_eq!(req[0].0, VISIBILITY);
    assert_eq!(out, format!("{PKG}: public\n"));
    let (out, _) = run(
        &["access", "get", "status", PKG, "--json"],
        vec![public.clone()],
    );
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap(),
        json!({(PKG):"public"})
    );
    let d = tempfile::tempdir().unwrap();
    let args = ["access", "get", "status"];
    assert!(invoke(d.path(), &args, vec![], false).0.contains("ENOENT"));
    let file = d.path().join("package.json");
    fs::write(&file, "[not:valid_json}").unwrap();
    assert!(
        invoke(d.path(), &args, vec![], false)
            .0
            .contains("EJSONPARSE")
    );
    fs::write(file, json!({"name":PKG}).to_string()).unwrap();
    assert_eq!(
        invoke(d.path(), &args, vec![public], true).0,
        format!("{PKG}: public\n")
    );
}
#[test]
fn set_visibility() {
    for (status, access) in [("public", "public"), ("private", "restricted")] {
        let (out, req) = run(
            &["access", "set", &format!("status={status}"), PKG],
            vec![json!({}), json!({"public":status=="public"})],
        );
        assert_eq!(req[0], (CHANGE.into(), json!({"access":access})));
        assert_eq!(req[1].0, VISIBILITY);
        assert_eq!(out, format!("{PKG}: {status}\n"));
    }
}
#[test]
fn package_publish_policy() {
    for alias in ["mfa", "2fa"] {
        for (level, body) in [
            ("none", json!({"publish_requires_tfa":false})),
            (
                "publish",
                json!({"publish_requires_tfa":true,"automation_token_overrides_tfa":false}),
            ),
            (
                "automation",
                json!({"publish_requires_tfa":true,"automation_token_overrides_tfa":true}),
            ),
        ] {
            let setting = format!("{alias}={level}");
            let (out, req) = run(&["access", "set", &setting, PKG], vec![json!({})]);
            assert!(out.is_empty());
            assert_eq!(req[0].0, CHANGE);
            assert_eq!(req[0].1, body);
            let (dry, _) = run(
                &["access", "set", &setting, PKG, "--dry-run", "--json"],
                vec![],
            );
            assert_eq!(
                serde_json::from_str::<Value>(&dry).unwrap(),
                json!({"dryRun":true,"package":PKG,"action":"set","details":body})
            );
        }
    }
}

// npm/cli test/lib/commands/org.js shares the same mock request helpers.
const ORG: &str = "orgname";
const USER: &str = "username";
#[test]
fn org_completion() {
    complete(&["org"], "set\nrm\nls\n", true);
    for sub in ["ls", "add", "rm", "set"] {
        complete(&["org", sub], "", true);
    }
    complete(&["org", "flurb"], "flurb not recognized", false);
}
#[test]
fn org_invalid_arguments() {
    let d = tempfile::tempdir().unwrap();
    for (args, msg) in [
        (vec!["org", "foo"], "EUSAGE"),
        (vec!["org", "add", "", USER], "`orgname` is required"),
        (vec!["org", "add", ORG, ""], "`username` is required"),
        (
            vec!["org", "add", ORG, USER, "person"],
            "`role` must be one of",
        ),
        (vec!["org", "rm", "", USER], "`orgname` is required"),
        (vec!["org", "rm", ORG], "`username` is required"),
        (vec!["org", "ls"], "`orgname` is required"),
    ] {
        let (err, _) = invoke(d.path(), &args, vec![], false);
        assert!(err.contains(msg), "{args:?} {err}");
    }
}
#[test]
fn org_add_formats() {
    for (flag, size, expected) in [
        (
            "",
            1,
            "Added username as developer to orgname. You now have 1 member in this org.\n",
        ),
        (
            "",
            5,
            "Added username as developer to orgname. You now have 5 members in this org.\n",
        ),
        ("--json", 1, ""),
        (
            "--parseable",
            1,
            "org\torgsize\tuser\trole\norgname\t1\tusername\tdeveloper\n",
        ),
        ("--silent", 1, ""),
    ] {
        let mut args = vec!["org", "add", ORG, USER];
        if !flag.is_empty() {
            args.push(flag);
        }
        let response = json!({"org":{"name":ORG,"size":size},"user":USER,"role":"developer"});
        let (out, req) = run(&args, vec![response.clone()]);
        assert_eq!(
            req[0],
            (
                "PUT /-/org/orgname/user".into(),
                json!({"user":USER,"role":"developer"})
            )
        );
        if flag == "--json" {
            assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), response);
        } else {
            assert_eq!(out, expected);
        }
    }
}
#[test]
fn org_rm_formats() {
    for (flag, roster, expected) in [
        (
            "",
            json!({}),
            "Successfully removed username from orgname. You now have 0 members in this org.\n",
        ),
        (
            "",
            json!({"one":"developer"}),
            "Successfully removed username from orgname. You now have 1 member in this org.\n",
        ),
        ("--json", json!({}), ""),
        (
            "--parseable",
            json!({}),
            "user\torg\tuserCount\tdeleted\nusername\torgname\t0\ttrue\n",
        ),
        ("--silent", json!({}), ""),
    ] {
        let mut args = vec!["org", "rm", ORG, USER];
        if !flag.is_empty() {
            args.push(flag);
        }
        let (out, req) = run(&args, vec![json!({}), roster]);
        assert_eq!(
            req[0],
            ("DELETE /-/org/orgname/user".into(), json!({"user":USER}))
        );
        assert_eq!(req[1].0, "GET /-/org/orgname/user");
        if flag == "--json" {
            assert_eq!(
                serde_json::from_str::<Value>(&out).unwrap(),
                json!({"org":ORG,"user":USER,"userCount":0,"deleted":true})
            );
        } else {
            assert_eq!(out, expected);
        }
    }
}
#[test]
fn org_roster_formats() {
    let full = json!({"one":"developer","two":"admin","three":"owner"});
    for (option, roster, expected) in [
        (
            "",
            full.clone(),
            "one - developer\nthree - owner\ntwo - admin\n",
        ),
        (
            USER,
            json!({"username":"admin","missing":"admin"}),
            "username - admin\n",
        ),
        (USER, json!({"missing":"admin"}), ""),
        ("--json", full.clone(), ""),
        (
            "--parseable",
            full.clone(),
            "user\trole\none\tdeveloper\ntwo\tadmin\nthree\towner\n",
        ),
        ("--silent", full.clone(), ""),
    ] {
        let mut args = vec!["org", "ls", ORG];
        if !option.is_empty() {
            args.push(option);
        }
        let (out, req) = run(&args, vec![roster]);
        assert_eq!(req[0].0, "GET /-/org/orgname/user");
        if option == "--json" {
            assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), full);
        } else {
            assert_eq!(out, expected);
        }
    }
}

#[test]
fn membership_usage_and_argument_errors_do_not_contact_the_registry() {
    let tmp = tempfile::tempdir().unwrap();
    for args in [
        &["org", "list", "sample"][..],
        &["team", "list", "sample"],
        &["org", "unknown"],
        &["team", "unknown"],
    ] {
        let (err, requests) = invoke(tmp.path(), args, vec![], false);
        assert!(requests.is_empty());
        assert!(
            err.starts_with("mod error code EUSAGE\nmod error\n"),
            "{err}"
        );
        assert!(
            err.contains(&format!("mod error Usage:\nmod error mod {} ", args[0])),
            "{err}"
        );
    }
    for args in [
        &["org", "ls"][..],
        &["org", "set", "example"],
        &["org", "add", "example", "user", "unknown"],
    ] {
        let (err, requests) = invoke(tmp.path(), args, vec![], false);
        assert!(requests.is_empty());
        assert!(
            err.contains(" argument ") && !err.contains("EUSAGE"),
            "{err}"
        );
    }
}
