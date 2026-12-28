//! The otplease callback contract in npm/cli lib/utils/auth.js.
//! The operation owns its config. A challenge response only lives for one retry.
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Challenge<'a> {
    Prompt(&'static str),
    Web {
        auth_url: &'a str,
        done_url: &'a str,
    },
}

/// The caller supplies terminal state and the operation. Web challenges are
/// opaque data. An opener must validate both URLs against its registry policy.
pub fn otplease<T, E>(
    stdin_tty: bool,
    stdout_tty: bool,
    mut operation: impl FnMut(Option<&str>) -> Result<T, E>,
    details: impl FnOnce(&E) -> (&str, &Value),
    respond: impl FnOnce(Challenge<'_>) -> Result<String, E>,
) -> Result<T, E> {
    let error = match operation(None) {
        Ok(result) => return Ok(result),
        Err(error) if stdin_tty && stdout_tty => error,
        Err(error) => return Err(error),
    };
    let (code, body) = details(&error);
    let prompt = Challenge::Prompt("This operation requires a one-time password.\nEnter OTP:");
    let challenge = match code {
        "EOTP" => {
            let url = |key: &str| body[key].as_str().filter(|value| !value.is_empty());
            match (url("authUrl"), url("doneUrl")) {
                (Some(auth_url), Some(done_url)) => Challenge::Web { auth_url, done_url },
                _ => prompt,
            }
        }
        "E401" if body.as_str().is_some_and(|s| s.contains("one-time pass")) => prompt,
        _ => return Err(error),
    };
    let reply = respond(challenge)?;
    operation(Some(&reply))
}
