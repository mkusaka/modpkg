//! Source identity and precedence from @npmcli/config/lib/index.js.
use crate::{Config, Layer, Source, definitions};
use std::{io, path::Path};

const EXCLUSIVE: &[&[&str]] = &[
    &["expect-results", "expect-result-count"],
    &["provenance", "provenance-file"],
    &["save-dev", "save-optional", "save-peer", "save-prod"],
];

impl Config {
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
        for group in EXCLUSIVE {
            let mut set = group
                .iter()
                .copied()
                .find(|key| self.source(key).is_some_and(|s| s != Source::Default));
            for &key in *group {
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
