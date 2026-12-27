//! npm/cli test/lib/utils/read-user-info.js with an in-memory input adapter.
use modpkg_cli::read_user_info::{Field, Input, Prompt, read};
use std::collections::VecDeque;

struct Mock {
    replies: VecDeque<String>,
    prompts: Vec<(String, bool)>,
    warnings: Vec<String>,
}

impl Mock {
    fn new(replies: &[&str]) -> Self {
        Self {
            replies: replies.iter().map(|s| s.to_string()).collect(),
            prompts: vec![],
            warnings: vec![],
        }
    }

    fn ask(&mut self, field: Field) -> String {
        read(self, field, None, "").unwrap()
    }
}

impl Input for Mock {
    type Error = &'static str;

    fn read(&mut self, prompt: Prompt<'_>) -> Result<String, Self::Error> {
        self.prompts.push((prompt.message.into(), prompt.silent));
        self.replies.pop_front().ok_or("cancelled")
    }

    fn validate(&self, field: Field, value: &str) -> Result<(), String> {
        match field {
            Field::Username if value == "invalid" => Err("invalid username".into()),
            Field::Email if value.starts_with("invalid") => Err("invalid email".into()),
            Field::Username | Field::Email => Ok(()),
            _ => panic!("unexpected validation"),
        }
    }

    fn warn(&mut self, message: &str) {
        self.warnings.push(message.into());
    }
}

#[test]
fn otp() {
    let mut input = Mock::new(&["1234", "bad", "12 34", &"aB".repeat(32)]);
    assert_eq!(input.ask(Field::Otp), "1234");
    assert_eq!(input.ask(Field::Otp), "1234");
    assert_eq!(input.ask(Field::Otp), "aB".repeat(32));
    assert_eq!(read(&mut input, Field::Otp, None, ""), Err("cancelled"));
}

#[test]
fn password() {
    let mut input = Mock::new(&["password", "", " spaces "]);
    assert_eq!(input.ask(Field::Password), "password");
    assert_eq!(input.ask(Field::Password), " spaces ");
    assert!(input.prompts.iter().all(|p| p.1));
}

#[test]
fn username() {
    assert_eq!(Mock::new(&["username"]).ask(Field::Username), "username");
}

#[test]
fn invalid_username() {
    let mut input = Mock::new(&["invalid", "valid"]);
    assert_eq!(input.ask(Field::Username), "valid");
    assert_eq!(input.warnings, ["invalid username"]);
}

#[test]
fn email() {
    assert_eq!(Mock::new(&["foo@bar.baz"]).ask(Field::Email), "foo@bar.baz");
}

#[test]
fn invalid_email() {
    let mut input = Mock::new(&["invalid@bar.baz", "foo@bar.baz"]);
    assert_eq!(input.ask(Field::Email), "foo@bar.baz");
    assert_eq!(input.warnings, ["invalid email"]);
}

#[test]
fn integration() {
    let mut input = Mock::new(&["regular-input", "secret-password"]);
    for (field, message, expected, silent) in [
        (Field::Username, "Username: ", "regular-input", false),
        (Field::Password, "Password: ", "secret-password", true),
    ] {
        assert_eq!(
            read(&mut input, field, Some(message), "").unwrap(),
            expected
        );
        assert_eq!(input.prompts.pop(), Some((message.to_owned(), silent)));
    }
}

#[test]
fn silent_metadata() {
    let mut input = Mock::new(&["username", "password"]);
    input.ask(Field::Username);
    input.ask(Field::Password);
    assert_eq!(
        input.prompts,
        [
            ("npm username: ".into(), false),
            ("npm password: ".into(), true)
        ]
    );
}
