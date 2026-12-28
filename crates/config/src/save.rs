//! npmrc editing for @npmcli/config. Preserve comments and literal placeholders.
use crate::{Config, Source, unquote};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, ErrorKind, Write},
    path::Path,
};

pub(crate) const DEFINITIONS: &[(&str, bool)] = &include!("definitions.in");
fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key == key.trim()
        && !key.chars().any(|c| c.is_control() || c.is_whitespace())
        && !key.contains(['=', ';', '#', '[', ']', '\\', '"', '\'', '$'])
        && key != "__proto__"
}
pub fn valid_option(key: &str) -> bool {
    if !valid_key(key) {
        return false;
    }
    if let Some(scope) = key
        .strip_prefix('@')
        .and_then(|key| key.strip_suffix(":registry"))
    {
        return !scope.is_empty() && !scope.contains([':', '/', '@']);
    }
    if let Some((host, field)) = key.strip_prefix("//").and_then(|s| s.rsplit_once(':')) {
        return !host.is_empty()
            && host.ends_with('/')
            && !host.contains(['@', '?'])
            && matches!(
                field,
                "_auth"
                    | "_authToken"
                    | "_password"
                    | "certfile"
                    | "email"
                    | "keyfile"
                    | "username"
            );
    }
    DEFINITIONS.iter().any(|(name, _)| *name == key)
}

impl Config {
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.layers
            .values()
            .flat_map(|v| v.keys().map(String::as_str))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
    }
    pub fn interpolated(&self, key: &str) -> bool {
        self.interpolated.contains(key)
    }
    pub fn save(&self, source: Source, changes: &BTreeMap<String, String>) -> io::Result<()> {
        self.save_ordered(source, changes, &[])
    }

    /// CLI assignments keep existing keys in place and append new keys
    /// in first-argument order. Only validated changes can be written.
    pub fn save_ordered(
        &self,
        source: Source,
        changes: &BTreeMap<String, String>,
        order: &[&str],
    ) -> io::Result<()> {
        let invalid = |msg| io::Error::new(ErrorKind::InvalidInput, msg);
        let path = self
            .paths
            .get(&source)
            .ok_or_else(|| invalid("invalid config location"))?;
        for (key, value) in changes {
            if !valid_key(key)
                || value.chars().any(char::is_control)
                || (!value.is_empty() && !valid_option(key))
            {
                return Err(invalid("not a valid npm option"));
            }
            if !value.is_empty() {
                if !crate::definitions::valid_policy(key, value) {
                    return Err(invalid(
                        "invalid dependency policy: expected all, none, or root",
                    ));
                }
                if DEFINITIONS.contains(&(key.as_str(), true)) {
                    return Err(invalid("deprecated npm option"));
                }
                if key == "_auth" {
                    return Err(invalid("authentication requires a registry-scoped key"));
                }
                if key.starts_with("//") && source == Source::Project {
                    return Err(invalid(
                        "protected credentials require user or global config",
                    ));
                }
            }
        }
        update(path, changes, order)
    }
}

// npm/cli node_modules/ini/lib/ini.js safe(). The CLI trims input
// before validation, while existing comments and section text stay raw.
fn ini_value(value: &str) -> io::Result<String> {
    let quoted = value.len() > 1
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\'')));
    if quoted || value.starts_with('[') || value.contains('=') || value.trim() != value {
        Ok(serde_json::to_string(value)?)
    } else {
        Ok(value.replace(';', "\\;").replace('#', "\\#"))
    }
}

fn update(path: &Path, changes: &BTreeMap<String, String>, order: &[&str]) -> io::Result<()> {
    let raw = match path.symlink_metadata() {
        Ok(meta) if !meta.is_file() => {
            return Err(io::Error::other("expected a regular npmrc file"));
        }
        Ok(_) => fs::read_to_string(path)?,
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut pending = BTreeMap::new();
    for (key, value) in changes {
        if !value.is_empty() {
            let quoted = if !order.is_empty() {
                ini_value(value)?
            } else if value.contains(['#', ';', '\\', '"', '\'']) || value.trim() != value {
                serde_json::to_string(value)?
            } else {
                value.clone()
            };
            pending.insert(key.as_str(), format!("{key}={quoted}"));
        }
    }
    let mut output = Vec::new();
    let mut lines = raw.lines().peekable();
    while let Some(line) = lines.peek() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            break;
        }
        let key = unquote(trimmed.split_once('=').map_or(trimmed, |(k, _)| k));
        let key = key.strip_suffix("[]").unwrap_or(&key);
        if !changes.contains_key(key) {
            output.push(line.to_string());
        } else if !order.is_empty()
            && let Some(line) = pending.remove(key)
        {
            output.push(line);
        }
        lines.next();
    }
    for &key in order {
        if let Some(line) = pending.remove(key) {
            output.push(line);
        }
    }
    output.extend(pending.into_values());
    output.extend(lines.map(String::from));
    let text = if output.is_empty() {
        String::new()
    } else {
        output.join(eol) + eol
    };
    if raw == text {
        return Ok(());
    }
    // npm removes a configuration file when its last setting is deleted.
    // Never delete a file containing comments, blank lines or other sections.
    if text.is_empty() && !changes.is_empty() {
        return match fs::remove_file(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            result => result,
        };
    }
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("invalid config path"))?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(text.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[test]
fn sorted_definitions() {
    assert!(DEFINITIONS.windows(2).all(|pair| pair[0].0 < pair[1].0));
    for &(key, _) in DEFINITIONS {
        assert!(!key.is_empty());
        assert!(valid_option(key), "{key}");
    }
}
