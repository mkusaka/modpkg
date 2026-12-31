//! Manifest load, update and save from @npmcli/package-json (ISC, see LICENSE).
use serde::Serialize;
use serde_json::{
    Map, Value,
    ser::{PrettyFormatter, Serializer},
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
pub use update_dependencies::update_dependencies;

static ENGLISH: std::sync::LazyLock<icu_collator::CollatorBorrowed<'static>> =
    std::sync::LazyLock::new(|| {
        icu_collator::Collator::try_new(icu_locale_core::locale!("en").into(), Default::default())
            .expect("compiled English collation data")
    });

/// English collation for npm dependency maps and existing Arborist/CLI lists.
pub fn compare_english(left: &str, right: &str) -> std::cmp::Ordering {
    ENGLISH.compare(left, right)
}

#[derive(Debug, Default)]
pub struct PackageJson {
    pub content: Value,
    pub filename: PathBuf,
    original: Option<String>,
}

pub fn parse(input: &str) -> Result<Value, String> {
    let value: Value = serde_json::from_str(input.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("EJSONPARSE: Invalid package.json: {e}"))?;
    if !value.is_object() {
        return Err("EJSONPARSE: expected a package object".into());
    }
    Ok(value)
}

fn format(input: &str) -> (&str, &str) {
    let source = input.trim_start_matches('\u{feff}');
    let tail = source.trim_start().strip_prefix('{').unwrap_or_default();
    let line = tail.trim_start_matches(['\r', '\n']);
    let nl = &tail[..tail.len() - line.len()];
    if source.is_empty() || source.trim() == "{}" {
        return (
            "  ",
            if source.contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            },
        );
    }
    if nl.is_empty() {
        return ("", "");
    }
    let length = line.len() - line.trim_start_matches([' ', '\t']).len();
    (&line[..length.min(10)], nl)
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
        let filename = filename.to_owned();
        let data = fs::read_to_string(&filename).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => format!("ENOENT: Could not read package.json: {e}"),
            _ => format!("Could not read package.json: {e}"),
        })?;
        let content = parse(&data).map_err(|err| {
            if filename.file_name().is_some_and(|name|name=="package.json") {
                let mut lines=data.lines();
                if lines.any(|s|s.starts_with("<<<<<<< ")) && lines.any(|s|s=="=======") && lines.any(|s|s.starts_with(">>>>>>> ")) {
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
        if !self.content.is_object() {
            return Err("Can not update without content. Please load or create".into());
        }
        let mut next = self.content.clone();
        let fields = changes
            .as_object()
            .ok_or("Content data must be an object")?;
        for (k, v) in fields {
            next[k] = v.clone();
        }
        update_dependencies(&mut next, &self.content, changes);
        if let Some(s) = changes.get("scripts")
            && !s.is_null()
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
            && !w.is_null()
            && !w
                .as_array()
                .is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string))
        {
            return Err("EWORKSPACESINVALID: workspaces should be an array of strings.".into());
        }
        self.content = next;
        Ok(())
    }

    /// Queryable edits the full object before passing it back through update().
    pub fn replace(&mut self, content: Value) -> Result<(), String> {
        let previous = std::mem::replace(&mut self.content, content);
        if let Err(err) = self.update(&self.content.clone()) {
            self.content = previous;
            return Err(err);
        }
        Ok(())
    }

    pub fn render(&self) -> Result<String, String> {
        let (indent, newline) = format(self.original.as_deref().unwrap_or_default());
        self.render_with_format(indent, newline)
    }

    /// Render using explicit indent and newline metadata as in npm's write-json.
    pub fn render_with_format(&self, indent: &str, newline: &str) -> Result<String, String> {
        let data = if indent.is_empty() {
            self.content.to_string()
        } else {
            let mut buffer = Vec::new();
            self.content
                .serialize(&mut Serializer::with_formatter(
                    &mut buffer,
                    PrettyFormatter::with_indent(indent.as_bytes()),
                ))
                .map_err(|e| e.to_string())?;
            String::from_utf8(buffer).map_err(|e| e.to_string())?
        };
        Ok(format!("{data}\n").replace('\n', newline))
    }

    pub fn save(&mut self) -> io::Result<()> {
        self.save_with_creation_mode(false)
    }

    fn save_with_creation_mode(&mut self, init_project: bool) -> io::Result<()> {
        #[cfg(not(unix))]
        let _ = init_project;
        if self.filename.as_os_str().is_empty() {
            return Err(io::Error::other("No package.json to save to"));
        }
        let text = self.render().map_err(io::Error::other)?;
        // An unchanged manifest does not require directory write access.
        if let Some(original) = &self.original
            && original.trim() == text.trim()
        {
            return Ok(());
        }
        let parent = self.filename.parent().unwrap_or(Path::new("."));
        #[cfg(unix)]
        let mut builder = tempfile::Builder::new();
        #[cfg(not(unix))]
        let builder = tempfile::Builder::new();
        // Node creates a new package.json with 0666 filtered by the process
        // umask. Other destinations and existing files keep private staging.
        #[cfg(unix)]
        if init_project
            && self.original.is_none()
            && self
                .filename
                .file_name()
                .is_some_and(|name| name == "package.json")
            && fs::symlink_metadata(&self.filename)
                .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o666));
        }
        let mut temp = builder.tempfile_in(parent)?;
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
