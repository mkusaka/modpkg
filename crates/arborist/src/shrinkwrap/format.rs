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

// json-stringify-nice uses localeCompare('en'). For printable ASCII keys,
// punctuation precedes digits and letters. Case breaks primary-order ties.
// Non-ASCII objects use ICU4X to match Node independently of the host locale.
const PRIMARY: [u8; 256] = {
    let mut weights = [0; 256];
    let mut i = 0;
    while i < weights.len() {
        weights[i] = (i as u8).to_ascii_lowercase();
        i += 1;
    }
    let punctuation = br#" _-,;:!?.'"()[]{}@*/\&#%`^+<=>|~$"#;
    i = 0;
    while i < punctuation.len() {
        weights[punctuation[i] as usize] = i as u8;
        i += 1;
    }
    weights
};

fn compare_keys(a: &str, b: &str) -> std::cmp::Ordering {
    let primary = |byte: u8| PRIMARY[byte as usize];
    a.bytes()
        .map(primary)
        .cmp(b.bytes().map(primary))
        .then_with(|| b.cmp(a))
}

static ENGLISH: std::sync::LazyLock<icu_collator::CollatorBorrowed<'static>> =
    std::sync::LazyLock::new(|| {
        icu_collator::Collator::try_new(icu_locale_core::locale!("en").into(), Default::default())
            .expect("compiled English collation data")
    });

fn sort(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(sort),
        Value::Object(map) if map.len() < 2 => map.values_mut().for_each(sort),
        Value::Object(map) => {
            let mut entries: Vec<_> = std::mem::take(map).into_iter().collect();
            // Use one comparator throughout the object, including mixed
            // ASCII and Unicode workspace names.
            let unicode = entries.iter().any(|(key, _)| !key.is_ascii());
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
                        if unicode {
                            ENGLISH.compare(a, b)
                        } else {
                            compare_keys(a, b)
                        }
                    })
            });
            // Rebuild the ordered object once, without growing and rehashing
            // the complete package table through each intermediate capacity.
            *map = serde_json::Map::with_capacity(entries.len());
            for (key, mut item) in entries {
                sort(&mut item);
                map.insert(key, item);
            }
        }
        _ => (),
    }
}

impl super::InstallReference<'_> {
    /// A byte-preserving no-op never needs to copy or sort the candidate.
    /// V1 migration synthesizes records, so compare that format with the
    /// original JSON instead of treating migrated records as input metadata.
    pub fn render_if_changed(&self, data: Value) -> Result<Option<String>, Error> {
        if self.original.version == 1 {
            let text = Shrinkwrap::render(&data, self.bytes)?;
            return Ok((text.as_bytes() != self.bytes).then_some(text));
        }
        if let (Some(input), Some(output)) = (self.fields.as_object(), data.as_object()) {
            if output.len() == input.len() + 1
                && input
                    .iter()
                    .all(|(key, value)| output.get(key) == Some(value))
                && data["packages"].as_object() == Some(&self.original.packages)
            {
                return Ok(None);
            }
        }
        let text =
            std::str::from_utf8(self.bytes).map_err(|e| Error::new("EJSONPARSE", e.to_string()))?;
        Shrinkwrap::render_changed(data, text).map(Some)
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
        Self::render_changed(data.clone(), text)
    }

    fn render_changed(data: Value, text: &str) -> Result<String, Error> {
        let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
        let indent = Self::detect_indent(stripped).unwrap_or("  ");
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let bom = stripped.len() != text.len();
        Self::stringify_owned(data, indent, newline, bom, text.len())
    }

    pub(super) fn detect_indent(text: &str) -> Option<&str> {
        text.lines().find_map(|line| {
            let trimmed = line.trim_start_matches([' ', '\t']);
            (trimmed.starts_with('"') && trimmed.len() < line.len())
                .then(|| &line[..(line.len() - trimmed.len()).min(10)])
        })
    }

    pub(super) fn stringify(
        data: &Value,
        indent: &str,
        newline: &str,
        bom: bool,
    ) -> Result<String, Error> {
        Self::stringify_owned(data.clone(), indent, newline, bom, 0)
    }

    fn stringify_owned(
        mut ordered: Value,
        indent: &str,
        newline: &str,
        bom: bool,
        previous_size: usize,
    ) -> Result<String, Error> {
        sort(&mut ordered);
        if indent.is_empty() {
            return serde_json::to_string(&ordered).map_err(|e| Error::new("EJSON", e.to_string()));
        }
        // Small edits usually preserve the lock's approximate size. Cap the
        // hint so pruning a large lock cannot reserve another full copy.
        // A single added line should not immediately double the buffer.
        let slack = (previous_size / 8).min(4096);
        let capacity = previous_size.saturating_add(slack).clamp(128, 1024 * 1024);
        let mut bytes = Vec::with_capacity(capacity);
        serde_json::to_writer_pretty(&mut bytes, &ordered)
            .map_err(|e| Error::new("EJSON", e.to_string()))?;
        let mut pretty =
            String::from_utf8(bytes).map_err(|e| Error::new("EJSON", e.to_string()))?;
        if !bom && indent == "  " && newline == "\n" {
            pretty.push('\n');
            return Ok(pretty);
        }
        // Include the trailing newline, BOM and each added carriage return.
        let extra = if newline == "\r\n" {
            pretty.matches('\n').count()
        } else {
            0
        };
        let prefix = if bom { "\u{feff}" } else { "" };
        let size = pretty.len() + extra + newline.len() + prefix.len();
        let mut rendered = String::with_capacity(size);
        rendered.push_str(prefix);
        for line in pretty.lines() {
            if indent == "  " {
                rendered.push_str(line);
            } else {
                let body = line.trim_start_matches(' ');
                for _ in 0..(line.len() - body.len()) / 2 {
                    rendered.push_str(indent);
                }
                rendered.push_str(body);
            }
            rendered.push_str(newline);
        }
        Ok(rendered)
    }
}
