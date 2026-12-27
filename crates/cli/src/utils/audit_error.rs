//! npm/cli lib/utils/audit-error.js for caller-approved diagnostic fields.
//! Registry responses, raw request headers and credentials are not inputs.
//! The CLI transport continues to expose only HTTP status codes on failure.
use crate::error_message::{redact, terminal};
use serde_json::{Value, json};

pub enum Body<'a> {
    Bytes(&'a [u8]),
    Json(&'a Value),
}

pub struct Failure<'a> {
    pub message: &'a str,
    pub method: &'a str,
    pub uri: &'a str,
    pub headers: &'a Value,
    pub status_code: &'a str,
    pub body: Body<'a>,
}

fn scrub(data: &Value) -> Value {
    match data {
        Value::String(text) => Value::String(redact(text).into_owned()),
        Value::Array(entries) => Value::Array(entries.iter().map(scrub).collect()),
        Value::Object(entries) => {
            let mut result = json!({});
            for (key, item) in entries {
                let name = key.to_ascii_lowercase();
                if !["auth", "cookie", "token", "password", "secret", "otp"]
                    .iter()
                    .any(|field| name.contains(*field))
                {
                    result[key.as_str()] = scrub(item);
                }
            }
            result
        }
        _ => data.clone(),
    }
}

pub fn handle(
    command: &str,
    failure: Option<&Failure<'_>>,
    json: bool,
    warn: impl FnOnce(&str, &str),
    output: impl FnOnce(&str),
) -> Result<bool, &'static str> {
    let Some(error) = failure else {
        return Ok(false);
    };
    if command != "audit" {
        return Ok(true);
    }
    warn("audit", &terminal(error.message));
    let body = match &error.body {
        Body::Bytes(bytes) => Value::String(redact(&String::from_utf8_lossy(bytes)).into_owned()),
        Body::Json(data) => scrub(data),
    };
    if json {
        let fields = json!({
            "message":redact(error.message),
            "method":error.method,
            "uri":redact(error.uri),
            "headers":scrub(error.headers),
            "statusCode":error.status_code,
            "body":body
        });
        output(&serde_json::to_string_pretty(&fields).unwrap());
    } else if let Some(text) = body.as_str() {
        output(&terminal(text));
    } else {
        output(&body.to_string());
    }
    Err("audit endpoint returned an error")
}
