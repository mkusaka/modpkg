//! Programmatic counterpart to npm/cli lib/cli/exit-handler.js. A host
//! consumes the session once, without registering process-global listeners.
use crate::{display::Display, npm::Npm, update_notifier::Notification};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    sync::mpsc::Receiver,
};

/// Only accept diagnostics intended for display. Never serialize a cause,
/// registry payload, command arguments, environment or raw backtrace.
#[derive(Debug)]
pub struct CommandFailure {
    pub message: String,
    pub code: Option<i32>,
    pub errno: Option<i32>,
    properties: Vec<(&'static str, String)>,
    report: Option<Box<Report>>,
    challenge: Option<Box<WebAuth>>,
    rejection: bool,
}

struct WebAuth {
    auth: String,
    done: String,
}

impl std::fmt::Debug for WebAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WebAuth(<redacted>)")
    }
}

#[derive(Debug)]
struct Report {
    directory: PathBuf,
    name: &'static str,
    body: &'static str,
}

impl Report {
    fn write(&self) -> io::Result<PathBuf> {
        if !std::fs::symlink_metadata(&self.directory)?.is_dir() {
            return Err(io::Error::other("invalid report directory"));
        }
        let mut file = tempfile::Builder::new()
            .prefix("mod-")
            .suffix(&format!("-{}", self.name))
            .tempfile_in(&self.directory)?;
        writeln!(
            file,
            "Log files:\n\n{}",
            crate::error_message::terminal(self.body)
        )?;
        file.flush()?;
        Ok(file.keep()?.1)
    }
}

impl CommandFailure {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            errno: None,
            properties: Vec::new(),
            report: None,
            challenge: None,
            rejection: false,
        }
    }

    /// A host may opt into npm's structured EOTP output with two public
    /// challenge URLs. Never copy a registry response into a diagnostic.
    pub fn webauth(auth: &str, done: &str) -> io::Result<Self> {
        for value in [auth, done] {
            if value.chars().any(|c| c.is_control() || c.is_whitespace())
                || !url::Url::parse(value).is_ok_and(|url| {
                    matches!(url.scheme(), "http" | "https")
                        && url.username().is_empty()
                        && url.password().is_none()
                        && url.query().is_none()
                        && url.fragment().is_none()
                })
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Expected public web authentication URLs",
                ));
            }
        }
        let summary = crate::error_report::WEBAUTH_SUMMARY;
        let mut error = Self::new(summary).property("code", "EOTP");
        error.challenge = Some(Box::new(WebAuth {
            auth: auth.into(),
            done: done.into(),
        }));
        Ok(error)
    }

    /// A host rejecting with a plain object supplies only its public fields.
    pub fn rejection(code: &str, message: &str) -> Self {
        fn quote(value: &str) -> String {
            crate::error_message::terminal(value)
                .replace('\\', "\\\\")
                .replace('\'', "\\'")
        }
        let mut error = Self::new(format!(
            "weird error {{ code: '{}', message: '{}' }}",
            quote(code),
            quote(message)
        ));
        error.rejection = true;
        error
    }

    /// Stack metadata is limited to a single public label, never a trace.
    pub fn property(mut self, key: &'static str, value: &str) -> Self {
        if matches!(
            key,
            "code" | "syscall" | "file" | "path" | "dest" | "errno" | "type" | "stack" | "pkgid"
        ) && value.len() <= 1024
            && !value.contains(['?', '#', '='])
            && !value.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            self.properties
                .push((key, crate::error_message::terminal(value).into_owned()));
        }
        self
    }

    /// Opt in to a public report template in an existing trusted directory.
    /// The host cannot accidentally pass runtime request data as the body.
    pub fn report(mut self, directory: &Path, name: &'static str, body: &'static str) -> Self {
        if let Some(stem) = name.strip_suffix(".txt")
            && !stem.is_empty()
            && stem.len() <= 80
            && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            self.report = Some(Box::new(Report {
                directory: directory.to_owned(),
                name,
                body,
            }));
        }
        self
    }

    fn status(&self) -> i32 {
        self.code.or(self.errno).filter(|&n| n != 0).unwrap_or(1)
    }
}

impl From<io::Error> for CommandFailure {
    fn from(error: io::Error) -> Self {
        Self {
            errno: error.raw_os_error(),
            ..Self::new(error.to_string())
        }
    }
}

pub struct SessionExit<O, E> {
    pub display: Display<O, E>,
    pub pending: Option<Receiver<Option<Notification>>>,
    npm: Option<Npm>,
    silent: bool,
}

impl<O: Write, E: Write> SessionExit<O, E> {
    pub fn new(npm: Option<Npm>, stdout: O, stderr: E) -> io::Result<Self> {
        let mut display = Display::new(stdout, stderr);
        let mut silent = false;
        if let Some(session) = npm.as_ref().filter(|s| s.loaded()) {
            let level = session.config.get("loglevel")?.unwrap_or("notice");
            silent = level == "silent";
            display.load("mod", level, false)?;
        }
        Ok(Self {
            display,
            pending: None,
            npm,
            silent,
        })
    }

    /// Run a host-provided command and drain buffered output even on failure.
    pub fn execute(
        mut self,
        command: &str,
        dispatch: impl FnOnce(&str, &[String], &mut Display<O, E>) -> Result<(), CommandFailure>,
    ) -> io::Result<i32> {
        let result = match self.npm.as_mut() {
            Some(npm) if npm.loaded() => {
                let display = &mut self.display;
                match npm.exec(command, None, |name, args| dispatch(name, args, display)) {
                    Ok(result) => result,
                    Err(error) => Err(error.into()),
                }
            }
            _ => Ok(()),
        };
        self.finish(result)
    }

    /// A host can receive a process termination event before the command
    /// returns. Preserve a nonzero status and never manufacture success.
    pub fn unexpected(mut self, status: Option<i32>) -> io::Result<i32> {
        let code = status.filter(|&n| n != 0).unwrap_or(1);
        if !self.npm.as_ref().is_some_and(Npm::loaded) {
            self.display.output(
                "error",
                &format!("Error: Process exited unexpectedly with code: {code}"),
            )?;
        } else if self.silent {
            self.display.output("error", "")?;
        } else {
            self.display
                .log("error", "", "Exit handler never called!")?;
            self.display.log(
                "error",
                "",
                "This is an error with mod itself. Please report it at https://github.com/mkusaka/modpkg/issues",
            )?;
        }
        self.display.flush()?;
        Ok(code)
    }

    pub fn finish(mut self, result: Result<(), CommandFailure>) -> io::Result<i32> {
        let early = match &self.npm {
            None => Some("Exit prior to setting npm in exit handler"),
            Some(npm) if !npm.loaded() => Some("Exit prior to config file resolving"),
            _ => None,
        };
        if let Some(reason) = early {
            let cause = result.err().or_else(|| {
                let config = &self.npm.as_ref()?.config;
                config.get("loglevel").err().map(CommandFailure::from)
            });
            let message = match &cause {
                Some(err) => format!("{reason}: {}", err.message),
                None => reason.to_owned(),
            };
            self.display.output("error", &message)?;
            self.display.flush()?;
            return Ok(cause.as_ref().map_or(1, CommandFailure::status));
        }
        let result =
            super::finish_with_notice(result, self.pending, self.silent, &mut self.display.stderr);
        let code = if let Err(err) = result {
            if let Some(code) = err.code {
                self.display.log("error", "code", &code.to_string())?;
            } else if !err.rejection
                && !err.properties.iter().any(|(key, _)| *key == "code")
                && let Some(code) = super::error_code(&err.message)
            {
                self.display.log("error", "code", code)?;
            }
            if let Some(errno) = err.errno {
                self.display.log("error", "errno", &errno.to_string())?;
            }
            for (key, value) in &err.properties {
                let level = match *key {
                    "type" | "stack" | "pkgid" => "verbose",
                    _ => "error",
                };
                self.display.log(level, key, value)?;
            }
            self.display.log("error", "", &err.message)?;
            if let Some(challenge) = &err.challenge
                && let Some(npm) = &self.npm
                && npm.config.get("json")? == Some("true")
            {
                let detail = crate::error_report::webauth_detail(&challenge.auth, &challenge.done);
                self.display.buffer_json(&serde_json::json!({
                    "error": {
                        "code": "EOTP",
                        "summary": crate::error_report::WEBAUTH_SUMMARY,
                        "detail": detail,
                        "authUrl": challenge.auth,
                        "doneUrl": challenge.done,
                    }
                }))?;
            }
            if let Some(report) = &err.report {
                match report.write() {
                    Ok(path) => self.display.log(
                        "error",
                        "",
                        &format!("For a full report see:\n{}", path.display()),
                    )?,
                    Err(error) => self.display.log(
                        "warn",
                        "",
                        &format!(
                            "Could not write error message to {}: error {error}",
                            report.name
                        ),
                    )?,
                }
            }
            err.status()
        } else {
            0
        };
        self.display.flush()?;
        Ok(code)
    }
}
