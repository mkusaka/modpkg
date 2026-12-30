//! Detailed diff output for reification, following npm/cli lib/utils/reify-output.js.
use serde_json::{Value, json};
use std::path::Path;

#[derive(Clone, Copy)]
pub struct Package<'a> {
    pub name: &'a str,
    pub version: Option<&'a str>,
    pub path: &'a Path,
}

impl Package<'_> {
    fn entry(&self) -> Value {
        let mut item = json!({"name":self.name});
        if let Some(version) = self.version {
            item["version"] = version.into();
        }
        // Arborist locations use '/', even when a native package path
        // contains drive and directory separators supplied by Windows.
        item["path"] = if cfg!(windows) && self.path.is_absolute() {
            self.path.to_string_lossy().replace('/', "\\").into()
        } else {
            json!(self.path)
        };
        item
    }
}

pub(crate) fn labels(color: bool) -> (&'static str, &'static str, &'static str) {
    if color {
        (
            "\x1b[32madd\x1b[39m",
            "\x1b[34mremove\x1b[39m",
            "\x1b[36mchange\x1b[39m",
        )
    } else {
        ("add", "remove", "change")
    }
}

#[derive(Default)]
pub struct Details {
    show: bool,
    color: bool,
    json: bool,
    lines: Vec<String>,
    add: Vec<Value>,
    remove: Vec<Value>,
    change: Vec<Value>,
}

impl Details {
    pub fn new(dry: bool, long: bool, json: bool) -> Self {
        Self {
            show: !json && (dry || long),
            json,
            ..Self::default()
        }
    }

    pub fn with_color(mut self, color: bool) -> Self {
        self.color = color;
        self
    }

    pub fn add(&mut self, ideal: Package<'_>, present: bool) {
        if self.show {
            let version = ideal.version.unwrap_or("undefined");
            let (add, _, _) = labels(self.color);
            self.lines.push(format!("{add} {} {version}", ideal.name));
        }
        // An optional package may disappear after planning, even though the
        // user still needs to see the attempted addition in the diff.
        if self.json && present {
            self.add.push(ideal.entry());
        }
    }

    pub fn remove(&mut self, actual: Package<'_>) {
        if self.show {
            let version = actual.version.unwrap_or("undefined");
            let (_, remove, _) = labels(self.color);
            self.lines
                .push(format!("{remove} {} {version}", actual.name));
        }
        if self.json {
            self.remove.push(actual.entry());
        }
    }

    pub fn change(&mut self, actual: Package<'_>, ideal: Package<'_>) {
        if self.show {
            let from = actual.version.unwrap_or("undefined");
            let to = ideal.version.unwrap_or("undefined");
            let (_, _, change) = labels(self.color);
            self.lines
                .push(format!("{change} {} {from} => {to}", actual.name));
        }
        if self.json {
            self.change
                .push(json!({"from":actual.entry(),"to":ideal.entry()}));
        }
    }

    pub fn lines(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().rev().map(String::as_str)
    }

    pub fn report(self, funding: u64) -> Value {
        super::json_summary(self.add, self.remove, self.change, 0, funding, None)
    }
}
