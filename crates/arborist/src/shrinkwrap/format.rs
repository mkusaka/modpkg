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

// JavaScript enumerates canonical array indices before all other own
// properties, including preferred keys, even after npm has sorted them.
// 2^32 - 1 is not an index and can represent the ordinary-key group.
fn index_rank(key: &str) -> u32 {
    match key.as_bytes() {
        b"0" => 0,
        [b'1'..=b'9', ..] => key.parse().unwrap_or(u32::MAX),
        _ => u32::MAX,
    }
}

// Emit npm's object order without cloning the candidate or rebuilding its
// hash tables. Most package metadata is already ordered. Sort borrowed
// entries only where necessary, preserving input order for collation ties.
struct Ordered<'a>(&'a Value);

impl serde_core::Serialize for Ordered<'_> {
    fn serialize<S: serde_core::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde_core::ser::SerializeMap;
        let map = match self.0 {
            Value::Object(map) => map,
            Value::Array(items) => return serializer.collect_seq(items.iter().map(Ordered)),
            scalar => return scalar.serialize(serializer),
        };
        let mut output = serializer.serialize_map(Some(map.len()))?;
        let unicode = map.len() > 1 && map.keys().any(|key| !key.is_ascii());
        let compare = |(a, x): &(&String, &Value), (b, y): &(&String, &Value)| {
            let rank = |name: &str| {
                PREFERRED
                    .iter()
                    .position(|key| *key == name)
                    .unwrap_or(PREFERRED.len())
            };
            index_rank(a)
                .cmp(&index_rank(b))
                .then_with(|| x.is_object().cmp(&y.is_object()))
                .then_with(|| rank(a).cmp(&rank(b)))
                .then_with(|| {
                    if unicode {
                        ENGLISH.compare(a, b)
                    } else {
                        compare_keys(a, b)
                    }
                })
        };
        if map.len() < 2 || map.iter().is_sorted_by(|a, b| compare(a, b).is_le()) {
            for (key, item) in map {
                output.serialize_entry(key, &Ordered(item))?;
            }
        } else {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by(compare);
            for (key, item) in entries {
                output.serialize_entry(key, &Ordered(item))?;
            }
        }
        output.end()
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
        if self.same_table(&data) {
            return Ok(None);
        }
        let text =
            std::str::from_utf8(self.bytes).map_err(|e| Error::new("EJSONPARSE", e.to_string()))?;
        Shrinkwrap::render_changed(&data, text).map(Some)
    }

    fn same_table(&self, data: &Value) -> bool {
        match (self.fields.as_object(), data.as_object()) {
            (Some(input), Some(output)) => {
                output.len() == input.len() + 1
                    && input
                        .iter()
                        .all(|(key, value)| output.get(key) == Some(value))
                    && data["packages"].as_object() == Some(&self.original.packages)
            }
            _ => false,
        }
    }

    /// A no-argument, saved install rewrites even an unchanged v3 package
    /// table using the project's manifest style. Frozen ci never takes this
    /// path. Return no staged file when npm's canonical output already fits.
    pub fn render_plain_install(
        &self,
        data: Value,
        project_manifest: &str,
        formatted: bool,
    ) -> Result<Option<String>, Error> {
        if self.original.version != 3 || !self.same_table(&data) {
            return self.render_if_changed(data);
        }
        let indent = if formatted {
            Shrinkwrap::detect_indent(project_manifest).unwrap_or("  ")
        } else {
            ""
        };
        let manifest = project_manifest.trim_start_matches('\u{feff}').trim_start();
        let newline = if formatted
            && manifest
                .strip_prefix('{')
                .is_some_and(|body| body.starts_with("\r\n"))
        {
            "\r\n"
        } else {
            "\n"
        };
        if newline == "\n" {
            // The common path compares directly to the borrowed input without
            // allocating another whole lock or asking the filesystem to write.
            let mut check = ByteMatch {
                rest: self.bytes,
                unequal: false,
            };
            use serde_core::Serialize;
            use std::io::Write;
            let compare = if indent.is_empty() {
                Ordered(&data).serialize(&mut serde_json::Serializer::new(&mut check))
            } else {
                Ordered(&data).serialize(&mut serde_json::Serializer::with_formatter(
                    &mut check,
                    serde_json::ser::PrettyFormatter::with_indent(indent.as_bytes()),
                ))
            };
            if let Err(error) = compare {
                if !check.unequal {
                    return Err(Error::new("EJSON", error.to_string()));
                }
            } else if (indent.is_empty() || check.write_all(b"\n").is_ok()) && check.rest.is_empty()
            {
                return Ok(None);
            }
        }
        let text =
            Shrinkwrap::stringify_with_hint(&data, indent, newline, false, self.bytes.len())?;
        Ok((text.as_bytes() != self.bytes).then_some(text))
    }
}

// Stop the optimistic comparison as soon as the first byte differs.
struct ByteMatch<'a> {
    rest: &'a [u8],
    unequal: bool,
}

impl std::io::Write for ByteMatch<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if let Some(rest) = self.rest.strip_prefix(bytes) {
            self.rest = rest;
            Ok(bytes.len())
        } else {
            self.unequal = true;
            Err(std::io::ErrorKind::InvalidData.into())
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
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
        Self::render_changed(data, text)
    }

    fn render_changed(data: &Value, text: &str) -> Result<String, Error> {
        let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
        let indent = Self::detect_indent(stripped).unwrap_or("  ");
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let bom = stripped.len() != text.len();
        Self::stringify_with_hint(data, indent, newline, bom, text.len())
    }

    pub(super) fn detect_indent(text: &str) -> Option<&str> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text).trim_start();
        let body = text.strip_prefix('{').or_else(|| text.strip_prefix('['))?;
        if !body.starts_with('\n') && !body.starts_with("\r\n") {
            return None;
        }
        let first = body.trim_start_matches(['\r', '\n']);
        let width = first.len() - first.trim_start_matches([' ', '\t']).len();
        (width > 0).then(|| &first[..width.min(10)])
    }

    pub(super) fn stringify(
        data: &Value,
        indent: &str,
        newline: &str,
        bom: bool,
    ) -> Result<String, Error> {
        Self::stringify_with_hint(data, indent, newline, bom, 0)
    }

    fn stringify_with_hint(
        data: &Value,
        indent: &str,
        newline: &str,
        bom: bool,
        previous_size: usize,
    ) -> Result<String, Error> {
        let ordered = Ordered(data);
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
