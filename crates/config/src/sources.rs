//! Source identity and precedence from @npmcli/config/lib/index.js.
use crate::{Config, Layer, Source, definitions};
use std::{
    io,
    path::{Path, PathBuf},
};

const EXCLUSIVE: &[&[&str]] = &[
    &["expect-results", "expect-result-count"],
    &["provenance", "provenance-file"],
    &["save-dev", "save-optional", "save-peer", "save-prod"],
];

impl Config {
    /// Check a CLI option as it is parsed, before the sorted layer loses
    /// insertion order. Even an explicit false selects an exclusive option.
    pub fn conflicting_cli_option(
        key: &str,
        cli: &std::collections::BTreeMap<String, String>,
    ) -> Option<&'static str> {
        EXCLUSIVE
            .iter()
            .find(|group| group.contains(&key))?
            .iter()
            .copied()
            .find(|&other| other != key && cli.contains_key(other))
    }

    /// Locate the nearest package root before optional workspace discovery.
    /// load_from receives the already resolved root from CLI callers.
    pub fn local_prefix(cwd: &Path, explicit: Option<&Path>) -> io::Result<PathBuf> {
        let cwd = std::path::absolute(cwd)?;
        if let Some(prefix) = explicit {
            return Ok(cwd.join(prefix));
        }
        for dir in cwd.ancestors() {
            if dir.join("package.json").is_file() || dir.join("node_modules").is_dir() {
                return Ok(dir.to_path_buf());
            }
        }
        Ok(cwd)
    }
    pub fn prefix(&self) -> Option<&Path> {
        if self.get("global") == Some("true") || self.get("location") == Some("global") {
            self.get("prefix").map(Path::new)
        } else {
            self.path(Source::Project)?.parent()
        }
    }

    /// The logical npmrc source. Keep path() as the write destination even
    /// when the corresponding layer has been skipped while loading.
    pub fn source_label(&self, source: Source) -> Option<String> {
        match source {
            Source::Default => Some("default values".into()),
            Source::Environment => Some("environment".into()),
            Source::Cli => Some("command line options".into()),
            Source::Project if self.project_skip.is_some() => self.project_skip.map(String::from),
            _ => self.path(source).map(|p| p.display().to_string()),
        }
    }
    pub(super) fn check_file_source(&self, source: Source, path: &Path) -> io::Result<()> {
        for (&previous, loaded) in &self.paths {
            if previous == source || previous == Source::Project && self.project_skip.is_some() {
                continue;
            }
            if loaded == path {
                let name = |s: Source| format!("{s:?}").to_ascii_lowercase();
                let display = if ["prefix", "userconfig", "globalconfig"]
                    .iter()
                    .any(|key| self.interpolated(key))
                {
                    "(protected)".to_owned()
                } else {
                    path.display().to_string()
                };
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "double-loading config \"{}\" as \"{}\", previously loaded as \"{}\"",
                        display,
                        name(source),
                        name(previous)
                    ),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn insert_layer(&mut self, source: Source, mut layer: Layer) -> io::Result<()> {
        definitions::validate_policies(&mut layer, source)?;
        if let Some(values) = layer.get("umask") {
            if let [raw] = values.as_slice()
                && let Some(mask) = parse_umask(raw)
            {
                layer.insert("umask".into(), vec![mask.to_string()]);
            } else {
                layer.remove("umask");
            }
        }
        for group in EXCLUSIVE {
            let mut set = group
                .iter()
                .copied()
                .find(|key| self.source(key).is_some_and(|s| s != Source::Default));
            // File layers retain declaration order even though the values
            // live in a sorted map. Fall back to definition order for keys
            // supplied programmatically or through the environment.
            let declared = self.file_keys(source).filter(|key| group.contains(key));
            for key in declared.chain(group.iter().copied()) {
                if !layer.contains_key(key) {
                    continue;
                }
                if let Some(other) = set
                    && key != other
                {
                    if source == Source::Environment && self.source(other) == Some(Source::Cli) {
                        layer.remove(key);
                        continue;
                    }
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("--{key} cannot be provided when using --{other}"),
                    ));
                }
                set = Some(key);
            }
        }
        self.layers.insert(source, layer);
        Ok(())
    }
}

// @npmcli/config/lib/umask.js treats strings beginning with 0 or 0o as
// octal. Other digit-only strings are decimal, including the literal "777".
pub(crate) fn parse_umask(raw: &str) -> Option<u64> {
    if let Some(octal) = raw.strip_prefix("0o").or_else(|| raw.strip_prefix('0')) {
        if raw == "0" {
            return Some(0);
        }
        if !octal.bytes().all(|d| matches!(d, b'0'..=b'7')) {
            return None;
        }
        u64::from_str_radix(octal, 8).ok()
    } else if raw.bytes().all(|d| d.is_ascii_digit()) {
        raw.parse().ok()
    } else {
        None
    }
}
