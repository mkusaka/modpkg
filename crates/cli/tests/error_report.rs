//! npm/cli test/lib/utils/error-message.js (ISC). The simple-message fixture
//! is extracted from tap-snapshots/test/lib/utils/error-message.js.test.cjs.
//! Error objects are represented by their message and enumerable fields.
use modpkg_cli::error_report::Context;
use serde_json::{Value, json};

fn context() -> Context<'static> {
    Context {
        node: "123.456.789-node",
        npm: "123.456.789-npm",
        command: Some("audit"),
        color: false,
    }
}

fn report(error: Value) -> Value {
    context().report(&error, |_, _, _| panic!("unexpected resolver"))
}

fn simple(code: &str) -> Value {
    json!({
        "code":code,"message":"foo","path":"/some/path","pkgid":"some@package",
        "file":"/some/file","stack":"dummy stack trace"
    })
}

#[test]
fn simple_messages() {
    let cases: Value = serde_json::from_str(include_str!("fixtures/error-report.json")).unwrap();
    let rows = cases.as_object().unwrap();
    assert_eq!(rows.len(), 23);
    for (code, expected) in rows {
        assert_eq!(&report(simple(code)), expected, "{code}");
    }
}

#[test]
fn engine_before_config() {
    let unloaded = Context {
        command: None,
        ..context()
    };
    let fixture = include_str!("fixtures/error-report.json");
    let expected: Value = serde_json::from_str(fixture).unwrap();
    let result = unloaded.report(&simple("EBADENGINE"), |_, _, _| unreachable!());
    assert_eq!(result, expected["EBADENGINE"]);
}

fn command() -> Value {
    json!({
        "message":"cmd err","cmd":"some command","signal":"SIGYOLO",
        "args":["a","r","g","s"],"stdout":"stdout","stderr":"stderr"
    })
}

#[test]
fn default_message() {
    let object = report(json!({"message":"error object"}));
    let string = report(json!("error string"));
    assert_eq!(object, json!({"summary":[["","error object"]],"detail":[]}));
    assert_eq!(string, json!({"summary":[["","error string"]],"detail":[]}));
    assert_eq!(
        report(command()),
        json!({
            "summary":[["","cmd err"]],
            "detail":[
                ["signal","SIGYOLO"],["command","some command","a","r","g","s"],
                ["","stdout"],["","stderr"]
            ]
        })
    );
}

#[test]
fn sanitized_arguments() {
    let mut error = command();
    let args = error["args"].as_array_mut().unwrap();
    args.push(json!("https://evil:password@npmjs.org"));
    assert_eq!(
        report(error),
        json!({
            "summary":[["","cmd err"]],
            "detail":[
                ["signal","SIGYOLO"],
                ["command","some command","a","r","g","s","https://evil:***@npmjs.org"],
                ["","stdout"],["","stderr"]
            ]
        })
    );
}

#[test]
fn webauth_challenge() {
    let auth = "https://registry.npmjs.org/-/auth/login/abc123";
    let done = "https://registry.npmjs.org/-/auth/done/abc123";
    let body = json!({"authUrl":auth,"doneUrl":done});
    let error = json!({"message":"nope","code":"EOTP","body":body});
    assert_eq!(
        report(error),
        json!({
            "summary":[["","This operation requires a one-time password."]],
            "detail":[
                ["","Open this URL in your browser to authenticate:"],
                ["","  https://registry.npmjs.org/-/auth/login/abc123"],
                ["",""],
                ["","After authenticating, your token can be retrieved from:"],
                ["","  https://registry.npmjs.org/-/auth/done/abc123"]
            ],
            "json":body
        })
    );
}

#[test]
fn resolution_report() {
    let ctx = Context {
        color: true,
        ..context()
    };
    let error = json!({"code":"ERESOLVE","message":"could not resolve"});
    let mut called = false;
    let result = ctx.report(&error, |diagnostic, terminal_color, file_color| {
        assert_eq!(diagnostic, &error);
        assert!(terminal_color);
        assert!(!file_color);
        called = true;
        ("explanation".into(), "report".into())
    });
    assert!(called);
    assert_eq!(
        result,
        json!({
            "summary":[["ERESOLVE","could not resolve"]],
            "detail":[["",""],["","explanation"]],
            "files":[["eresolve-report.txt","report"]]
        })
    );
}

#[test]
fn authentication_challenges() {
    let bearer = "Unable to authenticate, your authentication token seems to be invalid.";
    let basic = "Incorrect or missing password.";
    let login = "To correct this please try logging in again with:\n  npm login";
    let recovery = "If you were trying to login, change your password, create an authentication token or enable two-factor authentication then that means you likely typed your password in incorrectly.\nPlease try again, or recover your password at:\n  https://www.npmjs.com/forgot\n\nIf you were doing some other operation then your saved credentials are probably out of date.\nTo correct this please try logging in again with:\n  npm login";
    for (header, summary, detail) in [
        (
            r#"Bearer realm=do, charset="UTF-8", challenge="yourself""#,
            bearer,
            Some(login),
        ),
        (
            r#"Basic realm=by, charset="UTF-8", challenge="your friends""#,
            basic,
            Some(recovery),
        ),
        (
            r#"PickACardAnyCard realm=friday, charset="UTF-8""#,
            "challenge!",
            None,
        ),
        (r#"WashYourHands, charset="UTF-8""#, "challenge!", None),
    ] {
        let actual = report(json!({
            "headers":{"www-authenticate":[header],"authorization":"private"},
            "code":"E401","message":"challenge!"
        }));
        let lines = detail.map_or_else(|| json!([]), |s| json!([["", s]]));
        assert_eq!(actual, json!({"summary":[["",summary]],"detail":lines}));
    }
}

// npm's test harness preloads verbose lines before calling errorMessage.
// They must survive unmodified. Only a public stack label may be appended.
#[test]
fn permission_matrix() {
    use modpkg_cli::error_report::Permissions;
    let fixtures: Value =
        serde_json::from_str(include_str!("fixtures/error-permission.json")).unwrap();
    let cases = fixtures.as_array().unwrap();
    assert_eq!(cases.len(), 16);
    for case in cases {
        let shape = &case["shape"];
        let loaded = shape["loaded"] == true;
        let ctx = Permissions {
            windows: shape["windows"] == true,
            cache: loaded.then_some("/project/cache"),
            uid: 867,
            gid: 5309,
            public_stack: Some("dummy stack trace"),
        };
        let mut verbose = Vec::new();
        if loaded {
            verbose.extend([
                "title npm".to_owned(),
                r#"argv /"--fetch-retries/" /"0/" /"--cache/" /"/project/cache/" /"--loglevel/" /"silly/" /"--color/" /"false/""#.to_owned(),
                "logfile logs-max:10 dir:/project/cache/_logs/{DATE}-".to_owned(),
                "logfile /project/cache/_logs/{DATE}-debug-0.log".to_owned(),
            ]);
        }
        let base = |key: &str| {
            if shape[key] == true {
                "/project/cache"
            } else {
                "/not/cache/dir"
            }
        };
        let error = json!({
            "code":"EACCES","message":"whoopsie","stack":"dummy stack trace",
            "path":format!("{}/path",base("cachePath")),
            "dest":format!("{}/dest",base("cacheDest"))
        });
        let output = ctx.report(&error, |line| verbose.push(line.to_owned()));
        assert_eq!(output, case["expected"], "{shape}");
        assert_eq!(json!(verbose), case["verbose"], "{shape}");
    }
}

#[test]
fn permission_reports_do_not_echo_arbitrary_stacks_or_shell_expressions() {
    let error = json!({
        "code":"EPERM","path":"/tmp/$HOME/cache/sub","stack":"private stack"
    });
    let report = modpkg_cli::error_report::Permissions {
        windows: false,
        cache: Some("/tmp/$HOME/cache"),
        uid: 1,
        gid: 1,
        public_stack: None,
    }
    .report(&error, |_| panic!("private stack"));
    assert!(!report.to_string().contains("sudo"));
    assert!(!report.to_string().contains("private"));
}
