//! Native terminal output adapted from npm/cli lib/utils/display.js.
#[path = "display/render.rs"]
mod render;
use crate::error_message::terminal;
pub use render::{inspect, inspect_named};
use serde_json::Value;
use std::{
    collections::HashSet,
    io::{self, Write},
};

/// JS object keys that sort as array indices rather than by insertion.
pub fn array_index(key: &str) -> Option<u32> {
    if key.starts_with('+') || (key.starts_with('0') && key.len() > 1) {
        return None;
    }
    key.parse::<u32>().ok().filter(|&n| n != u32::MAX)
}

/// Merge buffered singleton objects as npm's getArrayOrObject does. Decide
/// whether this is an array before replacing any duplicate package names.
pub fn keyed_json(mut items: Vec<(String, Value)>) -> Value {
    if !items.is_empty()
        && items
            .iter()
            .enumerate()
            .all(|(i, (key, _))| array_index(key).map(|n| n as usize) == Some(i))
    {
        return Value::Array(items.into_iter().map(|(_, value)| value).collect());
    }
    // JS own-property order puts canonical array indices first. Retain
    // insertion order for all other keys, including 2^32 - 1.
    items.sort_by_key(|(key, _)| array_index(key).unwrap_or(u32::MAX));
    Value::Object(items.into_iter().collect())
}

fn index(level: &str) -> usize {
    match level {
        "error" => 1,
        "warn" => 2,
        "notice" => 3,
        "http" => 4,
        "info" => 5,
        "verbose" => 6,
        "silly" => 7,
        _ => 0,
    }
}

fn style(text: &str, role: &str, color: bool) -> String {
    if !color || text.is_empty() {
        return text.to_owned();
    }
    let code = match role {
        "heading" => return format!("\x1b[1m{text}\x1b[22m"),
        "title" => 94,
        "error" => 31,
        "warn" => 33,
        "notice" => 96,
        "http" => 32,
        "info" => 36,
        "verbose" => 34,
        "silly" => return format!("\x1b[34m\x1b[2m{text}\x1b[22m\x1b[39m"),
        _ => return text.to_owned(),
    };
    format!("\x1b[{code}m{text}\x1b[39m")
}

/// Style a log prefix without conflating a title with a message argument.
pub fn log_prefix(heading: &str, level: &str, title: &str, color: bool) -> String {
    [
        style(&terminal(heading), "heading", color),
        style(level, level, color),
        style(&terminal(title), "title", color),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

/// A display owns one command's buffers, deduplication and streams. Dropping
/// it discards the notice history without relying on global event listeners.
pub struct Display<O, E> {
    pub stdout: O,
    pub stderr: E,
    heading: String,
    level: usize,
    color: bool,
    paused: bool,
    notices: HashSet<(String, String)>,
    logs: Vec<(String, String, String)>,
    output: Vec<(bool, String)>,
}

impl<O: Write, E: Write> Display<O, E> {
    pub fn new(stdout: O, stderr: E) -> Self {
        Self {
            stdout,
            stderr,
            heading: String::new(),
            level: 0,
            color: false,
            paused: true,
            notices: HashSet::new(),
            logs: Vec::new(),
            output: Vec::new(),
        }
    }

    pub fn load(&mut self, heading: &str, level: &str, color: bool) -> io::Result<()> {
        self.heading = terminal(heading).into_owned();
        self.level = index(level);
        self.color = color;
        self.resume()
    }

    fn resume(&mut self) -> io::Result<()> {
        self.paused = false;
        for (level, title, message) in std::mem::take(&mut self.logs) {
            self.log(&level, &title, &message)?;
        }
        self.flush()
    }

    pub fn log(&mut self, level: &str, title: &str, message: &str) -> io::Result<()> {
        if self.paused {
            self.logs.push((level.into(), title.into(), message.into()));
            return Ok(());
        }
        let priority = index(level);
        if priority == 0 || priority > self.level {
            return Ok(());
        }
        if level == "notice"
            && self.level < index("verbose")
            && !self.notices.insert((title.into(), message.into()))
        {
            return Ok(());
        }
        let prefix = log_prefix(&self.heading, level, title, self.color);
        for line in terminal(message).split('\n') {
            writeln!(self.stderr, "{prefix} {line}")?;
        }
        Ok(())
    }

    /// Keep the Arborist formatter outside the terminal adapter.
    pub fn warn_resolve(
        &mut self,
        message: &str,
        conflict: &Value,
        explain: impl FnOnce(&Value, bool, usize) -> String,
    ) -> io::Result<()> {
        self.log("warn", "ERESOLVE", message)?;
        let detail = explain(conflict, self.color, 2);
        self.log("warn", "", &detail)
    }

    pub fn output(&mut self, level: &str, text: &str) -> io::Result<()> {
        let error = match level {
            "buffer" | "standard" => false,
            "error" => true,
            _ => return Ok(()),
        };
        let line = terminal(text);
        if self.paused || level == "buffer" {
            self.output.push((error, line.into_owned()));
        } else {
            self.write_line(error, &line)?;
        }
        Ok(())
    }

    fn write_line(&mut self, error: bool, line: &str) -> io::Result<()> {
        if error {
            writeln!(self.stderr, "{line}")
        } else {
            writeln!(self.stdout, "{line}")
        }
    }

    pub fn flush(&mut self) -> io::Result<()> {
        for (error, line) in std::mem::take(&mut self.output) {
            self.write_line(error, &line)?;
        }
        self.stdout.flush()?;
        self.stderr.flush()
    }

    /// Pause both streams until the prompt finishes, including cancellation.
    pub fn read<T>(
        &mut self,
        silent: Option<bool>,
        prompt: impl FnOnce(&mut Self) -> io::Result<T>,
    ) -> io::Result<T> {
        if self.paused {
            return Err(io::Error::other("display is already paused"));
        }
        self.paused = true;
        let result = prompt(self);
        if silent.unwrap_or(false) || result.is_err() {
            self.output.push((false, String::new()));
        }
        self.resume()?;
        result
    }
}

impl<O: Write, E: Write> Display<O, E> {
    /// Called by the terminal's clock, without spawning a timer thread.
    /// Elapsed time excludes pauses. Short commands never show a frame.
    pub fn progress_frame(&self, elapsed: std::time::Duration, unicode: bool) -> Option<char> {
        if self.paused || self.level == 0 {
            return None;
        }
        let time = elapsed.as_millis().checked_sub(200)?;
        let (frames, duration) = if unicode {
            ("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏", 80)
        } else {
            ("-\\|/", 130)
        };
        let index = time / duration % frames.chars().count() as u128;
        frames.chars().nth(index as usize)
    }

    /// Fallible inspectors can fail a second time during verbose reporting.
    /// Never ask the original object to render again on the emergency path.
    pub fn log_inspected(
        &mut self,
        level: &str,
        title: &str,
        mut inspect: impl FnMut() -> io::Result<String>,
        emergency: impl FnOnce(&str, io::Error, io::Error),
    ) -> io::Result<()> {
        const MESSAGE: &str = "attempt to log crashed";
        match inspect() {
            Ok(text) => self.log(level, title, &text),
            Err(first) => match inspect() {
                Ok(text) => {
                    let detail = format!("{MESSAGE} {title} {text} {first}");
                    self.log("verbose", "", &detail)
                }
                Err(second) => {
                    emergency(MESSAGE, first, second);
                    Ok(())
                }
            },
        }
    }

    /// Convert inspected values before cleaning, including custom formatters.
    pub fn standard(&mut self, value: impl std::fmt::Display) -> io::Result<()> {
        self.output("standard", &value.to_string())
    }

    /// Redact identifiers in buffered JSON. Explicit inline output still
    /// goes through terminal credential and control character sanitization.
    pub fn buffer_json(&mut self, value: &Value) -> io::Result<()> {
        let text = serde_json::to_string_pretty(value)?;
        self.output("buffer", &render::redact_ids(&text))
    }
}
