//! Manifest load, update and save from @npmcli/package-json (ISC, see LICENSE).
use serde::Serialize;
use serde_json::{
    Map, Value,
    ser::{CompactFormatter, Formatter, PrettyFormatter, Serializer},
};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

mod normalize;
mod prepare;
mod sort;
mod update_dependencies;
pub use normalize::{check_id_fields, field_label};
pub use update_dependencies::update_dependencies;

/// @npmcli/package-json's read-package.js retains the original read error.
pub const MANIFEST_IS_DIRECTORY: &str = concat!(
    "EISDIR: Could not read package.json: Error: ",
    "EISDIR: illegal operation on a directory, read"
);

#[derive(Debug, Default)]
pub struct PackageJson {
    pub content: Value,
    pub filename: PathBuf,
    original: Option<String>,
}

/// Format a syntax failure after BOM removal. json-parse-even-better-errors
/// quotes up to 20 code units before the last byte of a blank input.
pub fn syntax_error(input: &[u8], error: &serde_json::Error) -> String {
    if let Some(reason) = blank_json_error(input) {
        return format!("Invalid package.json: JSONParseError: {reason}");
    }
    format!("Invalid package.json: {error}")
}

/// The raw parser reports the same context without the read-package wrapper.
pub fn blank_json_error(input: &[u8]) -> Option<String> {
    if !input.iter().all(|b| b" \t\r\n".contains(b)) {
        return None;
    }
    let context = if input.is_empty() {
        "empty string".to_owned()
    } else {
        // Only ASCII JSON whitespace can reach this branch.
        let start = input.len().saturating_sub(21);
        let tail = String::from_utf8_lossy(&input[start..]);
        if start == 0 {
            serde_json::json!(tail).to_string()
        } else {
            format!("near {}", serde_json::json!(format!("...{tail}")))
        }
    };
    Some(format!("Unexpected end of JSON input while parsing {context}"))
}

pub fn parse(input: &str) -> Result<Value, String> {
    parse_manifest(input, false)
}

pub const NO_CONTENT: &str = "Can not normalize without content";

/// @npmcli/package-json/lib/normalize.js checks JavaScript truthiness
/// before any normalization step, including when called by pacote.
pub fn has_content(value: &Value) -> bool {
    !matches!(value, Value::Null | Value::Bool(false))
        && value.as_f64() != Some(0.0)
        && value.as_str() != Some("")
}

fn parse_manifest(input: &str, require_content: bool) -> Result<Value, String> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let value: Value = serde_json::from_str(input)
        .map_err(|e| format!("EJSONPARSE: {}", syntax_error(input.as_bytes(), &e)))?;
    if require_content && !has_content(&value) {
        return Err(NO_CONTENT.into());
    }
    if !value.is_object() {
        return Err("EJSONPARSE: expected a package object".into());
    }
    Ok(value)
}

fn split_newlines(input: &str) -> (&str, &str) {
    let mut line = input;
    while let Some(rest) = line
        .strip_prefix("\r\n")
        .or_else(|| line.strip_prefix('\n'))
    {
        line = rest;
    }
    (&input[..input.len() - line.len()], line)
}

fn format(input: &str) -> (&str, &str) {
    let source = input.strip_prefix('\u{feff}').unwrap_or(input);
    // json-parse-even-better-errors uses the EMPTY pattern only for
    // exactly {} followed by zero or more complete LF or CRLF sequences.
    if source.is_empty() || source == "{}" {
        return ("  ", "\n");
    }
    if let Some(suffix) = source.strip_prefix("{}")
        && split_newlines(suffix).1.is_empty()
    {
        return ("  ", suffix);
    }
    let tail = source.trim_start().strip_prefix('{').unwrap_or_default();
    let (nl, line) = split_newlines(tail);
    if nl.is_empty() {
        return ("", "");
    }
    // JSON permits only these four ASCII whitespace characters. As in
    // JSON.stringify, at most ten indent characters are significant.
    let length = line.len() - line.trim_start_matches([' ', '\t', '\r', '\n']).len();
    (&line[..length.min(10)], nl)
}

/// Render a generated JSON projection with ECMAScript Number spelling.
/// Use this for CLI output and generated pack metadata, never for saving
/// user manifests or lockfiles, where large integers must remain exact.
pub fn render_js_json<T: Serialize + ?Sized>(
    value: &T,
    indent: &str,
) -> serde_json::Result<String> {
    render_numbers(value, indent, false)
}

/// Render a generated JSON value with JavaScript property ordering and
/// Number spelling at every depth. The input's insertion order is retained.
pub fn render_js_value(value: &Value, indent: &str) -> serde_json::Result<String> {
    render_js_json(&JsonOrder(value), indent)
}

fn render_numbers<T: Serialize + ?Sized>(
    value: &T,
    indent: &str,
    exact_integers: bool,
) -> serde_json::Result<String> {
    let mut output = Vec::new();
    if indent.is_empty() {
        let format = JsNumbers(CompactFormatter, exact_integers);
        value.serialize(&mut Serializer::with_formatter(&mut output, format))?;
    } else {
        // JSON.stringify limits an explicit indentation string to ten
        // UTF-16 code units. Node replaces a split surrogate on UTF-8 output.
        let limited = (indent.len() > 10).then(|| {
            let units = indent.encode_utf16().take(10).collect::<Vec<_>>();
            String::from_utf16_lossy(&units)
        });
        let indent = limited.as_deref().unwrap_or(indent);
        let pretty = PrettyFormatter::with_indent(indent.as_bytes());
        let format = JsNumbers(pretty, exact_integers);
        value.serialize(&mut Serializer::with_formatter(&mut output, format))?;
    }
    String::from_utf8(output).map_err(serde::ser::Error::custom)
}

fn finish_document(mut data: String, newline: &str) -> String {
    data.push('\n');
    if newline == "\n" {
        data
    } else {
        data.replace('\n', newline)
    }
}

struct JsNumbers<F>(F, bool);

impl<F: Formatter> Formatter for JsNumbers<F> {
    // JSON.parse converts integer literals to binary64 too, including
    // values which serde_json can keep losslessly as i64 or u64.
    fn write_i64<W: Write + ?Sized>(&mut self, w: &mut W, value: i64) -> io::Result<()> {
        if self.1 {
            return self.0.write_i64(w, value);
        }
        self.write_f64(w, value as f64)
    }
    fn write_u64<W: Write + ?Sized>(&mut self, w: &mut W, value: u64) -> io::Result<()> {
        if self.1 {
            return self.0.write_u64(w, value);
        }
        self.write_f64(w, value as f64)
    }
    fn write_f64<W: Write + ?Sized>(&mut self, w: &mut W, value: f64) -> io::Result<()> {
        w.write_all(ryu_js::Buffer::new().format_finite(value).as_bytes())
    }

    fn begin_array<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_array(w)
    }
    fn begin_array_value<W: Write + ?Sized>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.0.begin_array_value(w, first)
    }
    fn end_array_value<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_array_value(w)
    }
    fn end_array<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_array(w)
    }
    fn begin_object<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_object(w)
    }
    fn begin_object_key<W: Write + ?Sized>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.0.begin_object_key(w, first)
    }
    fn begin_object_value<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_object_value(w)
    }
    fn end_object_value<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_object_value(w)
    }
    fn end_object<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_object(w)
    }
}

// JSON.stringify enumerates array-index keys before the remaining
// properties, including inside nested objects. Keep the caller's map intact.
struct JsonOrder<'a>(&'a Value);

impl Serialize for JsonOrder<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use normalize::object_key_index;

        match self.0 {
            Value::Array(items) => serializer.collect_seq(items.iter().map(JsonOrder)),
            Value::Object(map) => {
                let entries = map.iter().map(|(key, value)| (key, JsonOrder(value)));
                if map.keys().is_sorted_by_key(|k| object_key_index(k)) {
                    return serializer.collect_map(entries);
                }
                let mut ordered: Vec<_> = entries.collect();
                ordered.sort_by_key(|(key, _)| object_key_index(key));
                serializer.collect_map(ordered)
            }
            value => value.serialize(serializer),
        }
    }
}

impl PackageJson {
    /// Create a detached manifest. It has no filesystem context and cannot be saved.
    pub fn from_content(content: Value) -> Result<Self, String> {
        if !content.is_object() {
            return Err("Content data must be an object".into());
        }
        Ok(Self {
            content,
            ..Self::default()
        })
    }

    /// Equivalent to load(path, { create: true }). Only create missing files.
    pub fn load_or_create(dir: &Path) -> Result<Self, String> {
        let path = dir.join("package.json");
        match path.try_exists() {
            Ok(false) => Ok(Self::create(dir)),
            _ => Self::load_file(&path),
        }
    }

    pub fn load(dir: &Path) -> Result<Self, String> {
        Self::load_file(&dir.join("package.json"))
    }

    /// Read a manifest or lockfile with its original indentation and line endings.
    pub fn load_file(filename: &Path) -> Result<Self, String> {
        Self::read_file(filename, false)
    }

    /// Read the manifest for a caller about to run normalization.
    pub fn load_for_normalize(dir: &Path) -> Result<Self, String> {
        Self::read_file(&dir.join("package.json"), true)
    }

    fn read_file(filename: &Path, require_content: bool) -> Result<Self, String> {
        let filename = filename.to_owned();
        let package = filename
            .file_name()
            .is_some_and(|name| name == "package.json");
        let bytes = fs::read(&filename).map_err(|e| match e.kind() {
            io::ErrorKind::IsADirectory if package => MANIFEST_IS_DIRECTORY.to_owned(),
            // Windows can refuse the directory at open time. Node's readFile
            // reports EISDIR, but keep access errors on regular files intact.
            #[cfg(windows)]
            io::ErrorKind::PermissionDenied
                if package && filename.symlink_metadata().is_ok_and(|m| m.is_dir()) =>
            {
                MANIFEST_IS_DIRECTORY.to_owned()
            }
            io::ErrorKind::NotFound => format!("ENOENT: Could not read package.json: {e}"),
            io::ErrorKind::NotADirectory => format!("ENOTDIR: Could not read package.json: {e}"),
            _ => format!("Could not read package.json: {e}"),
        })?;
        // @npmcli/package-json lib/read-package.js uses readFile(..., 'utf8').
        // Keep lockfiles and the pre-save byte comparison strict.
        let data = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(err) if package => String::from_utf8_lossy(err.as_bytes()).into_owned(),
            Err(err) => return Err(format!("Could not read package.json: {err}")),
        };
        let content = parse_manifest(&data, require_content).map_err(|err| {
            if package {
                let mut lines = data.lines();
                if lines.any(|s| s.starts_with("<<<<<<< "))
                    && lines.any(|s| s == "=======")
                    && lines.any(|s| s.starts_with(">>>>>>> "))
                {
                    return "EJSONPARSE: Merge conflict detected in your package.json.\n\nPlease resolve the package.json conflict and retry.".to_owned();
                }
            }
            err
        })?;
        Ok(Self {
            filename,
            content,
            original: Some(data),
        })
    }

    pub fn create(dir: &Path) -> Self {
        Self {
            filename: dir.join("package.json"),
            content: Value::Object(Map::new()),
            original: None,
        }
    }

    pub fn update(&mut self, changes: &Value) -> Result<(), String> {
        self.content = Self::updated(&self.content, changes)?;
        Ok(())
    }

    fn updated(original: &Value, changes: &Value) -> Result<Value, String> {
        if !original.is_object() {
            return Err("Can not update without content. Please load or create".into());
        }
        // orderDeps uses Object.keys, and updateScripts validates
        // Object.entries before spreading the value into a new object.
        // Arrays and strings supply indexed entries in both cases.
        let mut ordered = std::borrow::Cow::Borrowed(changes);
        for key in update_dependencies::TYPES.into_iter().chain(["scripts"]) {
            let value = &changes[key];
            if !normalize::present(value) {
                continue;
            }
            let entries = match value {
                Value::Array(items) => items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| (i.to_string(), item.clone()))
                    .collect(),
                // Only split when every UTF-16 unit is representable as
                // a Rust string. Otherwise keep the original value.
                Value::String(s) if s.chars().all(|c| c.len_utf16() == 1) => s
                    .chars()
                    .enumerate()
                    .map(|(i, c)| (i.to_string(), Value::String(c.to_string())))
                    .collect(),
                Value::Bool(_) | Value::Number(_) => Map::new(),
                _ => continue,
            };
            ordered.to_mut()[key] = Value::Object(entries);
        }
        let changes = ordered.as_ref();
        let mut next = original.clone();
        let fields = changes
            .as_object()
            .ok_or("Content data must be an object")?;
        // npm runs the specialized updaters in order, then appends other
        // properties. This matters for newly inserted keys on unsorted save.
        for key in update_dependencies::TYPES {
            if normalize::present(&changes[key]) {
                next[key] = changes[key].clone();
            }
        }
        update_dependencies(&mut next, original, changes);
        if let Some(s) = changes.get("scripts")
            && normalize::present(s)
            && !s
                .as_object()
                .is_some_and(|m| m.values().all(Value::is_string))
        {
            return Err(
                "ESCRIPTSINVALID: package.json scripts should be a key-value pair of strings."
                    .into(),
            );
        }
        if let Some(w) = changes.get("workspaces")
            && normalize::present(w)
            && !w
                .as_array()
                .is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string))
        {
            return Err("EWORKSPACESINVALID: workspaces should be an array of strings.".into());
        }
        for key in ["scripts", "workspaces"] {
            if normalize::present(&changes[key]) {
                next[key] = changes[key].clone();
            }
        }
        // replace() already supplied the complete edited manifest.
        // Its unknown fields are present in the working copy.
        if !std::ptr::eq(original, changes) {
            for (k, v) in fields {
                let key = k.as_str();
                let known = matches!(key, "scripts" | "workspaces");
                if !known && !update_dependencies::TYPES.contains(&key) {
                    next[k] = v.clone();
                }
            }
        }
        Ok(next)
    }

    /// Queryable edits the full object before passing it back through update().
    pub fn replace(&mut self, content: Value) -> Result<(), String> {
        self.content = Self::updated(&content, &content)?;
        Ok(())
    }

    /// pacote/lib/dir.js generates a temporary manifest when stripping
    /// patchedDependencies. Retain the original indentation and newlines
    /// but serialize numbers as JSON.stringify would.
    pub fn render_for_pack(&self) -> Result<String, String> {
        let (indent, newline) = format(self.original.as_deref().unwrap_or_default());
        let text = render_js_value(&self.content, indent).map_err(|e| e.to_string())?;
        Ok(finish_document(text, newline))
    }

    pub fn render(&self) -> Result<String, String> {
        let (indent, newline) = format(self.original.as_deref().unwrap_or_default());
        self.render_with_format(indent, newline)
    }

    /// Render using explicit indent and newline metadata as in npm's write-json.
    pub fn render_with_format(&self, indent: &str, newline: &str) -> Result<String, String> {
        let content = JsonOrder(&self.content);
        let data = render_numbers(&content, indent, true).map_err(|e| e.to_string())?;
        Ok(finish_document(data, newline))
    }

    pub fn save(&mut self) -> io::Result<()> {
        self.save_rendered(Self::render)
    }

    fn save_rendered(
        &mut self,
        render: impl FnOnce(&Self) -> Result<String, String>,
    ) -> io::Result<()> {
        if self.filename.as_os_str().is_empty() {
            return Err(io::Error::other("No package.json to save to"));
        }
        let text = render(self).map_err(io::Error::other)?;
        // An unchanged manifest does not require directory write access.
        if let Some(original) = &self.original
            && original.trim_matches(normalize::js_space) == text.trim_matches(normalize::js_space)
        {
            return Ok(());
        }
        self.persist(text)
    }

    /// Write a lockfile with a caller-supplied serializer. The original bytes
    /// provide formatting hints and remain the precondition for replacement.
    pub fn save_with(
        &mut self,
        render: impl FnOnce(&Value, &[u8]) -> Result<String, String>,
    ) -> io::Result<()> {
        let Some(original) = &self.original else {
            return Err(io::Error::other("Expected a previously loaded file"));
        };
        let text = render(&self.content, original.as_bytes()).map_err(io::Error::other)?;
        if *original == text {
            return Ok(());
        }
        self.persist(text)
    }

    fn persist(&mut self, text: String) -> io::Result<()> {
        let parent = self.filename.parent().unwrap_or(Path::new("."));
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(text.as_bytes())?;
        if let Some(original) = &self.original {
            let meta = fs::symlink_metadata(&self.filename)?;
            if !meta.is_file()
                || meta.permissions().readonly()
                || fs::read_to_string(&self.filename)? != *original
            {
                return Err(io::Error::other(
                    "package.json was modified or is not a writable regular file",
                ));
            }
            temp.as_file().set_permissions(meta.permissions())?;
            temp.persist(&self.filename)?;
        } else {
            temp.persist_noclobber(&self.filename)?;
        }
        self.original = Some(text);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn custom_lock_renderer_cannot_replace_an_intervening_edit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("package-lock.json");
        fs::write(&path, "{}").unwrap();
        let mut lock = PackageJson::load_file(&path).unwrap();
        let other = r#"{"custom":"other"}"#;
        let result = lock.save_with(|_, previous| {
            assert_eq!(previous, b"{}");
            fs::write(&path, other).unwrap();
            Ok(r#"{"custom":"saved"}"#.into())
        });
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), other);
    }

    // npm/cli 7acc3775 pacote/lib/dir.js #tarOptions uses JSON.stringify
    // for the temporary archive copy only, never the original manifest.
    #[test]
    fn pack_projection_uses_js_numbers_without_rounding_saved_integers() {
        let source = r#"{"numbers":[-0.0,1.0,1e-7,1e-6,1e20,1e21,9007199254740993],"text":"1e-6"}"#;
        let content = parse(source).unwrap();
        let pkg = PackageJson::from_content(content).unwrap();
        let text = render_js_json(&JsonOrder(&pkg.content), "").unwrap();
        let numbers = "[0,1,1e-7,0.000001,100000000000000000000,1e+21,9007199254740992]";
        assert_eq!(text, format!(r#"{{"numbers":{numbers},"text":"1e-6"}}"#));
        let packed = pkg.render_for_pack().unwrap();
        assert!(packed.contains("    9007199254740992\n"));
        let saved = pkg.render().unwrap();
        assert!(saved.contains("    9007199254740993\n"));
    }

    // npm/package-json v8.0.0 test/update-dependencies.js "existing
    // package.json with optionalDependencies", extended to indexed inputs.
    #[test]
    fn update_enumerates_array_entries_before_optional_dedupe() {
        let mut pkg = PackageJson::from_content(json!({"peerDependencies":{"x":"*"}})).unwrap();
        let edits = json!({
            "dependencies": ["a", "b"],
            "optionalDependencies": ["c"],
            "devDependencies": [null, true, "1.2.3"],
            "peerDependencies": []
        });
        pkg.update(&edits).unwrap();
        assert_eq!(pkg.content["dependencies"], json!({"1":"b"}));
        assert_eq!(pkg.content["optionalDependencies"], json!({"0":"c"}));
        let dev = json!({"0":null,"1":true,"2":"1.2.3"});
        assert_eq!(pkg.content["devDependencies"], dev);
        assert!(pkg.content.get("peerDependencies").is_none());
        assert_eq!(edits["dependencies"], json!(["a", "b"]));
    }

    // npm/package-json v8.0.0 lib/update-dependencies.js orderDeps
    // and emptyDepType use JS truthiness before enumerating the keys.
    #[test]
    fn update_enumerates_truthy_scalar_dependency_sections() {
        let original = json!({"dependencies":{"x":"1"}});
        for value in [json!(false), json!(0), json!(""), Value::Null] {
            let mut pkg = PackageJson::from_content(original.clone()).unwrap();
            pkg.update(&json!({"dependencies":value})).unwrap();
            assert_eq!(pkg.content, original);
        }
        let mut pkg = PackageJson::from_content(original).unwrap();
        let edits = json!({"dependencies":true,"devDependencies":-1,"peerDependencies":"aé"});
        pkg.update(&edits).unwrap();
        assert_eq!(pkg.content, json!({"peerDependencies":{"0":"a","1":"é"}}));
    }

    // @npmcli/package-json v8.0.0 lib/index.js save() uses JSON.stringify.
    #[test]
    fn save_formats_floats_as_js_numbers_and_keeps_exact_integer_literals() {
        let source = r#"{"values":[-0.0,1.0,1e-7,1e-6,1e20,1e21,-9007199254740993]}"#;
        let pkg = PackageJson::from_content(parse(source).unwrap()).unwrap();
        assert_eq!(
            pkg.render_with_format("", "").unwrap(),
            r#"{"values":[0,1,1e-7,0.000001,100000000000000000000,1e+21,-9007199254740993]}"#
        );
        assert!(pkg.render().unwrap().contains("    0.000001,\n"));
    }

    // npm/cli 7acc3775 json-parse-even-better-errors EMPTY and FORMAT
    // captures are preserved by @npmcli/package-json v8.0.0 save().
    #[test]
    fn formatting_keeps_complete_newline_runs_and_whitespace() {
        for nl in ["\n", "\r\n", "\n\n", "\r\n\r\n", "\n\r\n"] {
            let raw = format!("{{}}{nl}");
            assert_eq!(format(&raw), ("  ", nl));
        }
        for raw in [" {}", "{} ", "{}\t\n", "{}\r", "{\r  \"name\":\"x\"}"] {
            assert_eq!(format(raw), ("", ""));
        }
        assert_eq!(format("{}"), ("  ", "\n"));
        assert_eq!(format("{\n  \n  \"name\":\"x\"}"), ("  \n  ", "\n"));
        assert_eq!(format("{\r\n\t\"name\":\"x\"}"), ("\t", "\r\n"));
    }

    // @npmcli/package-json v8.0.0 save() uses JSON.stringify. Object
    // property order must not depend on indentation or newline settings.
    #[test]
    fn rendering_numeric_keys_preserves_the_original_manifest() {
        let raw = r#"{"name":"demo","02":0,"2":1,"1":2,"+1":3}"#;
        let pkg = PackageJson::from_content(parse(raw).unwrap()).unwrap();
        let expected = r#"{"1":2,"2":1,"name":"demo","02":0,"+1":3}"#;
        assert_eq!(pkg.render_with_format("", "").unwrap(), expected);
        let pretty = pkg.render_with_format("\t", "\r\n").unwrap();
        assert!(pretty.starts_with("{\r\n\t\"1\": 2,\r\n\t\"2\": 1,"));
        assert_eq!(parse(&pretty).unwrap().to_string(), expected);
        assert_eq!(pkg.content.to_string(), raw);
    }

    // npm/package-json v8.0.0 test/index.js "do not overwite unchanged
    // file on EOF line added/removed". The same trim also ignores a BOM.
    #[test]
    fn no_op_save_preserves_a_bom_until_a_real_edit() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("package.json");
        for text in [
            "\u{feff}{}",
            "\u{feff}{\"name\":\"demo\"}",
            "\u{feff}{\r\n\t\"name\": \"demo\"\r\n}\r\n",
        ] {
            fs::write(&file, text).unwrap();
            let mut pkg = PackageJson::load(dir.path()).unwrap();
            pkg.save().unwrap();
            assert_eq!(fs::read_to_string(&file).unwrap(), text);
            pkg.content["name"] = "edited".into();
            pkg.save().unwrap();
            let changed = fs::read_to_string(&file).unwrap();
            assert!(!changed.starts_with('\u{feff}'));
            assert_eq!(parse(&changed).unwrap()["name"], "edited");
        }
    }

    // npm/package-json v8.0.0 test/index.js "custom formatting" and
    // lib/index.js save() pass the indent metadata to JSON.stringify.
    #[test]
    fn explicit_indentation_uses_javascript_string_length() {
        let pkg = PackageJson::from_content(serde_json::json!({"name":"x"})).unwrap();
        let pair = "\u{1f600}";
        for (input, prefix) in [
            (" ".repeat(13), " ".repeat(10)),
            ("\t".repeat(12), "\t".repeat(10)),
            (pair.repeat(6), pair.repeat(5)),
            (format!("         {pair}"), "         \u{fffd}".into()),
        ] {
            let text = pkg.render_with_format(&input, "\n").unwrap();
            let packed = render_js_json(&pkg.content, &input).unwrap();
            assert_eq!(packed, text.trim_end());
            assert_eq!(text, format!("{{\n{prefix}\"name\": \"x\"\n}}\n"));
        }
    }

    // @npmcli/package-json v8.0.0 lib/read-package.js decodes as UTF-8.
    // Keep the native write guard and the separate lockfile reader strict.
    #[test]
    fn reading_replacement_characters_does_not_permit_lossy_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("package.json");
        let bytes = b"{\"description\":\"bad\xff\"}";
        fs::write(&path, bytes).unwrap();
        let mut pkg = PackageJson::load(dir.path()).unwrap();
        assert_eq!(pkg.content["description"], "bad\u{fffd}");
        pkg.content["description"] = "changed".into();
        assert!(pkg.save().is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes.as_slice());

        let lock = dir.path().join("package-lock.json");
        fs::write(&lock, bytes).unwrap();
        assert!(PackageJson::load_file(&lock).is_err());
    }
}
