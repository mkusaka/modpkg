//! npm/cli test/lib/commands/profile.js:972. Synthetic inputs only.
use modpkg_cli::{
    profile::{Output, disable_tfa},
    read_user_info::{Field, Input, Prompt},
};
use serde_json::{Value, json};

#[derive(Default)]
struct Replies {
    reads: usize,
}

impl Input for Replies {
    type Error = (&'static str, Value);

    fn read(&mut self, prompt: Prompt<'_>) -> Result<String, Self::Error> {
        self.reads += 1;
        assert!(prompt.default.is_empty());
        match self.reads {
            1 => {
                assert!(prompt.silent);
                assert_eq!(prompt.message, "npm password: ");
                Ok("password1234".into())
            }
            2 => {
                assert_eq!(
                    prompt.message,
                    "This operation requires a one-time password.\nEnter OTP:"
                );
                Ok("1234".into())
            }
            _ => panic!("unexpected prompt"),
        }
    }

    fn validate(&self, _: Field, _: &str) -> Result<(), String> {
        panic!("unexpected identity validation")
    }

    fn warn(&mut self, _: &str) {
        panic!("unexpected warning")
    }
}

#[test]
fn requests_otp() {
    for (output, expected) in [
        (Output::Plain, "Two factor authentication disabled."),
        (Output::Json, r#"{"tfa":false}"#),
        (Output::Parseable, "tfa\tfalse"),
    ] {
        let mut replies = Replies::default();
        let mut attempts = 0;
        let result = disable_tfa(
            &mut replies,
            (true, true),
            output,
            |change, otp| {
                attempts += 1;
                assert_eq!(
                    change,
                    &json!({"tfa":{"password":"password1234","mode":"disable"}})
                );
                if attempts == 1 {
                    assert_eq!(otp, None);
                    Err(("EOTP", Value::Null))
                } else {
                    assert_eq!(otp, Some("1234"));
                    Ok(())
                }
            },
            |error| (error.0, &error.1),
            |_, _| panic!("unexpected web challenge"),
        )
        .unwrap();
        assert_eq!(attempts, 2);
        assert_eq!(replies.reads, 2);
        assert_eq!(result, expected);
    }
}

#[test]
fn no_challenge_retry_without_both_terminals() {
    for tty in [(false, true), (true, false)] {
        let mut replies = Replies::default();
        let mut attempts = 0;
        let result = disable_tfa(
            &mut replies,
            tty,
            Output::Plain,
            |_, otp| {
                attempts += 1;
                assert_eq!(otp, None);
                Err(("EOTP", Value::Null))
            },
            |error| (error.0, &error.1),
            |_, _| panic!("unexpected web challenge"),
        );
        assert_eq!(result.unwrap_err().0, "EOTP");
        assert_eq!(attempts, 1);
        assert_eq!(replies.reads, 1);
    }
}
