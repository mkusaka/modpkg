//! npm shrinkwrap's preferred keys and scalar-before-object order.
use crate::{Error, Shrinkwrap};
use serde_json::Value;

const PREFERRED: [&str; 8] = [
    "name",
    "version",
    "lockfileVersion",
    "resolved",
    "integrity",
    "requires",
    "packages",
    "dependencies",
];

fn sort(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(sort),
        Value::Object(map) => {
            let mut entries: Vec<_> = std::mem::take(map).into_iter().collect();
            entries.sort_by(|(a, x), (b, y)| {
                let rank = |name: &str| {
                    PREFERRED
                        .iter()
                        .position(|key| *key == name)
                        .unwrap_or(PREFERRED.len())
                };
                x.is_object()
                    .cmp(&y.is_object())
                    .then_with(|| rank(a).cmp(&rank(b)))
                    .then_with(|| {
                        a.bytes()
                            .map(|b| b.to_ascii_lowercase())
                            .cmp(b.bytes().map(|b| b.to_ascii_lowercase()))
                    })
                    .then_with(|| a.cmp(b))
            });
            for (key, mut item) in entries {
                sort(&mut item);
                map.insert(key, item);
            }
        }
        _ => (),
    }
}

impl Shrinkwrap {
    /// For unchanged locks, preserve the exact bytes (including any BOM).
    /// Otherwise mirror the reference file's indentation and line endings.
    pub fn render(data: &Value, reference: &[u8]) -> Result<String, Error> {
        let text =
            std::str::from_utf8(reference).map_err(|e| Error::new("EJSONPARSE", e.to_string()))?;
        let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
        if !reference.is_empty()
            && serde_json::from_str::<Value>(stripped).as_ref().ok() == Some(data)
        {
            return Ok(text.to_owned());
        }
        let indent = stripped
            .lines()
            .find_map(|line| {
                let trimmed = line.trim_start_matches([' ', '\t']);
                (trimmed.starts_with('"') && trimmed.len() < line.len())
                    .then(|| &line[..(line.len() - trimmed.len()).min(10)])
            })
            .unwrap_or("  ");
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let mut ordered = data.clone();
        sort(&mut ordered);
        let pretty = serde_json::to_string_pretty(&ordered)
            .map_err(|e| Error::new("EJSON", e.to_string()))?;
        let mut rendered = String::with_capacity(pretty.len() + 1);
        if stripped.len() != text.len() {
            rendered.push('\u{feff}');
        }
        for line in pretty.lines() {
            let body = line.trim_start_matches(' ');
            for _ in 0..(line.len() - body.len()) / 2 {
                rendered.push_str(indent);
            }
            rendered.push_str(body);
            rendered.push_str(newline);
        }
        Ok(rendered)
    }
}
