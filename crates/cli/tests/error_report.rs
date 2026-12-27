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
