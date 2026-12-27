//! npm/cli test/lib/utils/audit-error.js using synthetic display data.
use modpkg_cli::audit_error::{Body, Failure, handle};
use serde_json::json;

fn run(failure: &Failure<'_>, json: bool) -> String {
    let mut warnings = vec![];
    let mut stdout = String::new();
    let result = handle(
        "audit",
        Some(failure),
        json,
        |title, message| warnings.push(format!("{title} {message}")),
        |text| stdout.push_str(text),
    );
    assert_eq!(result, Err("audit endpoint returned an error"));
    assert_eq!(warnings, ["audit message"]);
    stdout
}

#[test]
fn body_text() {
    let failure = Failure {
        message: "message",
        method: "POST",
        uri: "https://example.com/not/a/registry",
        headers: &json!({"head":["ers"]}),
        status_code: "420",
        body: Body::Bytes(b"body error text"),
    };
    assert_eq!(run(&failure, false), "body error text");
}

#[test]
fn body_json() {
    let body = json!({"response":"body"});
    let failure = Failure {
        message: "message",
        method: "POST",
        uri: "https://username:password@example.com/not/a/registry",
        headers: &json!({"head":["ers"]}),
        status_code: "420",
        body: Body::Json(&body),
    };
    let expected = r#"{
  "message": "message",
  "method": "POST",
  "uri": "https://username:***@example.com/not/a/registry",
  "headers": {
    "head": [
      "ers"
    ]
  },
  "statusCode": "420",
  "body": {
    "response": "body"
  }
}"#;
    assert_eq!(run(&failure, true), expected);
}

#[test]
fn sensitive_fields() {
    let body = json!({"nested":[{"token":"hidden"}]});
    let headers = json!({"Authorization":"hidden","Set-Cookie":"hidden","npm-otp":"hidden"});
    let failure = Failure {
        message: "message",
        method: "POST",
        uri: "https://example.com/",
        headers: &headers,
        status_code: "420",
        body: Body::Json(&body),
    };
    assert!(!run(&failure, true).contains("hidden"));
}
