//! Terminal error reporting following npm/cli lib/cli/exit-handler.js.
use super::error_message;
use serde_json::{Value, json};

pub fn merge_error(
    buffers: impl IntoIterator<Item = Value>,
    code: Option<&str>,
    summary: &str,
    detail: &str,
) -> Value {
    let mut output = serde_json::Map::new();
    for value in buffers {
        if let Value::Object(fields) = value {
            output.extend(fields);
        }
    }
    let code = code.or_else(|| {
        summary
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .find(|word| {
                word.starts_with('E')
                    && word.len() > 1
                    && word
                        .bytes()
                        .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == b'_')
            })
    });
    let mut error =
        json!({"summary":error_message::redact(summary),"detail":error_message::redact(detail)});
    if let Some(code) = code {
        error["code"] = code.into();
    }
    output.insert("error".into(), error);
    Value::Object(output)
}

#[derive(Default)]
pub struct ExitHandler {
    pub json: bool,
    pub silent: bool,
    pub written: bool,
}

impl ExitHandler {
    pub fn options(&mut self, args: &[String]) {
        let mut iter = args.iter().map(String::as_str).take_while(|a| *a != "--");
        while let Some(arg) = iter.next() {
            match arg {
                "--json" | "--json=true" => self.json = true,
                "--json=false" | "--no-json" => self.json = false,
                "--silent" | "-s" => self.silent = true,
                "--loglevel" => self.silent = iter.next() == Some("silent"),
                s if s.starts_with("--loglevel=") => self.silent = s == "--loglevel=silent",
                _ => {}
            }
        }
    }
    pub fn report(&self, message: &str) {
        if self.json && !self.written {
            let (summary, detail) = error_message::describe(message);
            let code = message
                .split_once(": ")
                .map(|(code, _)| code)
                .filter(|code| {
                    code.starts_with('E')
                        && code.len() > 1
                        && code
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                });
            let error = merge_error([], code, summary, &detail);
            println!("{}", serde_json::to_string_pretty(&error).unwrap());
        }
        if !self.silent {
            eprintln!("mod error {}", error_message::redact(message));
        }
    }
}
