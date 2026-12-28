//! Interaction contract from npm/cli lib/commands/profile.js. The caller
//! owns the profile status check, trusted transport and terminal I/O.
use crate::{
    auth::{Challenge, otplease},
    read_user_info::{Field, Input, read},
};
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub enum Output {
    Plain,
    Json,
    Parseable,
}

/// Confirm disabling an active factor. Submit the same change on a single
/// challenge retry, with the one-time reply outside the profile body.
/// The caller must validate any web challenge before handling its URLs.
pub fn disable_tfa<I: Input>(
    input: &mut I,
    tty: (bool, bool),
    output: Output,
    mut submit: impl FnMut(&Value, Option<&str>) -> Result<(), I::Error>,
    details: impl FnOnce(&I::Error) -> (&str, &Value),
    web: impl FnOnce(&str, &str) -> Result<String, I::Error>,
) -> Result<&'static str, I::Error> {
    let password = read(input, Field::Password, None, "")?;
    let change = json!({"tfa":{"mode":"disable","password":password}});
    otplease(
        tty.0,
        tty.1,
        |otp| submit(&change, otp),
        details,
        |challenge| match challenge {
            Challenge::Prompt(label) => read(input, Field::Otp, Some(label), ""),
            Challenge::Web { auth_url, done_url } => web(auth_url, done_url),
        },
    )?;
    Ok(match output {
        Output::Plain => "Two factor authentication disabled.",
        Output::Json => r#"{"tfa":false}"#,
        Output::Parseable => "tfa\tfalse",
    })
}
