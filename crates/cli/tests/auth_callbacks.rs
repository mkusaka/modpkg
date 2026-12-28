//! npm/cli test/lib/utils/auth.js with the same in-memory collaborators.
use modpkg_cli::auth::{Challenge, otplease};
use serde_json::{Value, json};

#[derive(Debug, PartialEq)]
struct Failure(&'static str, Value);

fn details(error: &Failure) -> (&str, &Value) {
    (error.0, &error.1)
}

fn reply(challenge: Challenge<'_>) -> Result<String, Failure> {
    assert!(matches!(
        challenge,
        Challenge::Prompt("This operation requires a one-time password.\nEnter OTP:")
    ));
    Ok("1234".into())
}

#[test]
fn returns_function_results_on_success() {
    let result = otplease(
        true,
        true,
        |_| Ok("test string"),
        details,
        |_| panic!("unexpected prompt"),
    );
    assert_eq!(result.unwrap(), "test string");
}

#[test]
fn returns_function_results_on_otp_success() {
    let result = otplease(
        true,
        true,
        |otp| match otp {
            None => Err(Failure("EOTP", Value::Null)),
            Some("1234") => Ok("success"),
            _ => panic!("unexpected value"),
        },
        details,
        reply,
    );
    assert_eq!(result.unwrap(), "success");
}

#[test]
fn prompts_for_otp_for_eotp() {
    let opts = json!({"some":"prop"});
    let result = otplease(
        true,
        true,
        |otp| {
            let mut next = opts.clone();
            next["otp"] = otp.ok_or(Failure("EOTP", Value::Null))?.into();
            Ok(next)
        },
        details,
        reply,
    );
    assert_eq!(result.unwrap(), json!({"some":"prop","otp":"1234"}));
    assert_eq!(opts, json!({"some":"prop"}));
}

#[test]
fn returns_function_results_on_webauth_success() {
    let result = otplease(
        true,
        true,
        |otp| {
            if let Some(value) = otp {
                assert_eq!(value, "1234");
                return Ok("success");
            }
            Err(Failure(
                "EOTP",
                json!({"authUrl":"https://example.invalid/auth","doneUrl":"https://example.invalid/done"}),
            ))
        },
        details,
        |challenge| {
            let Challenge::Web { auth_url, done_url } = challenge else {
                panic!("expected web challenge")
            };
            assert_eq!(auth_url, "https://example.invalid/auth");
            assert_eq!(done_url, "https://example.invalid/done");
            Ok("1234".into())
        },
    );
    assert_eq!(result.unwrap(), "success");
}

#[test]
fn prompts_for_otp_for_401() {
    let result = otplease(
        true,
        true,
        |otp| {
            let value = otp.ok_or_else(|| Failure("E401", json!("one-time pass required")))?;
            Ok(json!({"otp":value}))
        },
        details,
        reply,
    );
    assert_eq!(result.unwrap(), json!({"otp":"1234"}));
}

#[test]
fn does_not_prompt_for_non_otp_errors() {
    for code in ["E401", "OTHER"] {
        let result = otplease::<(), _>(
            true,
            true,
            |_| Err(Failure(code, json!("nope"))),
            details,
            |_| panic!("unexpected prompt"),
        );
        assert_eq!(result.unwrap_err(), Failure(code, json!("nope")));
    }
}

#[test]
fn does_not_prompt_if_stdin_or_stdout_is_not_a_tty() {
    for (input, output) in [(false, false), (true, false), (false, true)] {
        let result = otplease::<(), _>(
            input,
            output,
            |_| Err(Failure("EOTP", json!("nope"))),
            details,
            |_| panic!("unexpected prompt"),
        );
        assert_eq!(result.unwrap_err(), Failure("EOTP", json!("nope")));
    }
}

#[test]
fn second_challenge_is_returned_without_reprompting() {
    let mut attempts = 0;
    let result = otplease::<(), _>(
        true,
        true,
        |_| {
            attempts += 1;
            Err(Failure("EOTP", json!(attempts)))
        },
        details,
        reply,
    );
    assert_eq!(result.unwrap_err(), Failure("EOTP", json!(2)));
    assert_eq!(attempts, 2);
}
