//! Prompt policy from npm/cli lib/utils/read-user-info.js. The caller owns
//! terminal I/O, validation and warning delivery. Never log prompt replies.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Username,
    Email,
    Password,
    Otp,
}

impl Field {
    fn prompt(self) -> &'static str {
        match self {
            Self::Username => "npm username: ",
            Self::Email => "email (this will be public): ",
            Self::Password => "npm password: ",
            Self::Otp => concat!(
                "This command requires a one-time password (OTP) from your authenticator app.\n",
                "Enter one below. You can also pass one on the command line by appending --otp=123456.\n",
                "For more information, see:\n",
                "https://docs.npmjs.com/getting-started/using-two-factor-authentication\n",
                "Enter OTP: "
            ),
        }
    }
}

pub struct Prompt<'a> {
    pub message: &'a str,
    pub default: &'a str,
    pub silent: bool,
}

pub trait Input {
    type Error;

    /// Honor silent prompts or return an error if echo cannot be disabled.
    fn read(&mut self, prompt: Prompt<'_>) -> Result<String, Self::Error>;
    fn validate(&self, field: Field, value: &str) -> Result<(), String>;
    fn warn(&mut self, message: &str);
}

pub fn read<I: Input>(
    input: &mut I,
    field: Field,
    message: Option<&str>,
    initial: &str,
) -> Result<String, I::Error> {
    let mut value = initial.to_owned();
    loop {
        value = input.read(Prompt {
            message: message.unwrap_or_else(|| field.prompt()),
            default: &value,
            silent: field == Field::Password,
        })?;
        if value.is_empty() {
            continue;
        }
        match field {
            Field::Password => return Ok(value),
            Field::Otp => {
                if value.bytes().all(|b| b.is_ascii_digit() || b == b' ')
                    || value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Ok(value.replace(' ', ""));
                }
            }
            Field::Username | Field::Email => match input.validate(field, &value) {
                Ok(()) => return Ok(value.trim().to_owned()),
                Err(message) => input.warn(&message),
            },
        }
    }
}
