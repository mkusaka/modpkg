//! Advisory npm option checks for configuration editors and embedders.
//! Values are never included in reports. This is distinct from the mandatory
//! source and policy checks performed during normal configuration loading.
use crate::{Config, Source, definition::Definition, typed_field};
use serde_json::Value;
use std::collections::BTreeMap;
use url::Url;

#[derive(Debug, Eq, PartialEq)]
pub struct Issue {
    pub source: Source,
    pub position: usize,
    pub key: String,
    pub reason: String,
    pub deprecated: bool,
}

#[derive(Default)]
pub struct Report {
    issues: Vec<Issue>,
}

impl Report {
    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    pub fn valid(&self) -> bool {
        self.issues.iter().all(|issue| issue.deprecated)
    }

    /// Preserve positional order and repeated CLI inputs. Validate typed
    /// options before resolving paths so a missing path is not coerced to
    /// the literal filename "true". Unknown names belong to Diagnostics.
    pub fn check<'a>(
        &mut self,
        source: Source,
        values: impl IntoIterator<Item = (&'a str, &'a Value)>,
        definitions: &[Definition],
    ) {
        let mut deprecated = Vec::new();
        for (position, (key, value)) in values.into_iter().enumerate() {
            let Some(def) = definitions.iter().find(|d| d.key == key) else {
                continue;
            };
            let types = def
                .types
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(std::slice::from_ref(&def.types));
            let list = types.iter().any(|ty| ty == "Array");
            let items = value
                .as_array()
                .filter(|_| list)
                .map(Vec::as_slice)
                .unwrap_or(std::slice::from_ref(value));
            for item in items {
                if let Some(reason) = invalid(types, item, list) {
                    self.issues.push(Issue {
                        source,
                        position,
                        key: key.into(),
                        reason,
                        deprecated: false,
                    });
                }
            }
            if let Some(reason) = def.deprecation() {
                deprecated.push(Issue {
                    source,
                    position,
                    key: key.into(),
                    reason: reason.into(),
                    deprecated: true,
                });
            }
        }
        self.issues.extend(deprecated);
    }

    /// Validate loaded npmrc files in load order, including overridden keys.
    pub fn check_files(&mut self, config: &Config, definitions: &[Definition]) {
        let layers = config.display_layers();
        for source in [
            Source::Builtin,
            Source::Project,
            Source::User,
            Source::Global,
        ] {
            if let Some(keys) = config.file_key_order.get(&source) {
                let values = keys
                    .iter()
                    .filter_map(|key| Some((key.as_str(), layers.get(&source)?.get(key)?)));
                self.check(source, values, definitions);
            }
        }
    }
}

fn invalid(types: &[Value], item: &Value, list: bool) -> Option<String> {
    if types.contains(item) && !item.is_string() {
        return None;
    }
    if types.iter().any(|ty| ty == "URL") {
        let url = item.as_str().and_then(|s| Url::parse(s).ok());
        return url
            .is_none_or(|u| !u.has_host())
            .then(|| "Must be full url with \"http://\"".into());
    }
    if types.iter().any(|ty| ty == "Path") {
        return (!item.is_string()).then(|| "Must be valid filesystem path".into());
    }
    if types.iter().any(|ty| ty == "Number") {
        if item.is_number() || item.as_str().and_then(typed_field::number).is_some() {
            return None;
        }
        return Some(if list {
            "Must be one or more numeric value".into()
        } else {
            "Must be numeric value".into()
        });
    }
    // Only literal enums are checked here. Mixed constructors require npm's
    // per-type coercion, which is handled by the typed parser.
    if (item != "Array" && types.contains(item))
        || types.iter().any(|ty| {
            matches!(
                ty.as_str(),
                Some("String" | "Boolean" | "Date" | "SemVer" | "Umask")
            )
        })
    {
        return None;
    }
    let expected = types
        .iter()
        .filter(|ty| *ty != "Array")
        .map(|ty| {
            ty.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| ty.to_string())
        })
        .collect::<Vec<_>>();
    if expected.is_empty() {
        return None;
    }
    let one = if list { "one or more" } else { "one" };
    Some(format!("Must be {one} of: {}", expected.join(", ")))
}

impl Config {
    /// Source labels for layers that actually loaded. Unlike path(), this
    /// excludes missing files that can still serve as write destinations.
    pub fn loaded_sources(&self) -> BTreeMap<Source, String> {
        self.layers
            .keys()
            .filter_map(|&source| Some((source, self.source_label(source)?)))
            .collect()
    }

    pub fn is_default(&self, key: &str) -> bool {
        match self.source(key) {
            Some(source) => source == Source::Default,
            None => self.display_layers()[&Source::Default].contains_key(key),
        }
    }
}
