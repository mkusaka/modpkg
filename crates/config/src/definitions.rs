//! Display values from @npmcli/config/lib/definitions/definitions.js. Keep the
//! presentation layer separate from runtime overrides. In particular, omitted
//! credentials, registries and policy switches must never become CLI choices.
use crate::{Config, Source};
use serde_json::{Value, json};
use std::{collections::BTreeMap, env, io::IsTerminal, path::Path};

impl Config {
    pub fn path(&self, source: Source) -> Option<&Path> {
        self.paths.get(&source).map(|p| p.as_path())
    }

    pub fn display_layers(&self) -> BTreeMap<Source, BTreeMap<String, Value>> {
        let mut defaults: BTreeMap<String, Value> =
            serde_json::from_str(include_str!("defaults.json"))
                .expect("checked-in npm definitions");
        let var = |key: &str| env::var(key).ok().filter(|s| !s.is_empty());
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
            .into_iter()
            .find_map(var)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let windows = cfg!(windows);
        let shell = var(if windows { "ComSpec" } else { "SHELL" })
            .unwrap_or_else(|| if windows { "cmd" } else { "sh" }.into());
        let editor = var("EDITOR")
            .or_else(|| var("VISUAL"))
            .unwrap_or_else(|| if windows { "notepad.exe" } else { "vi" }.into());
        let interactive = std::io::stderr().is_terminal() && std::io::stdout().is_terminal();
        for (key, value) in [
            ("color", json!(var("NO_COLOR").is_none_or(|s| s == "0"))),
            (
                "unicode",
                json!(locale.ends_with("utf8") || locale.ends_with("utf-8")),
            ),
            (
                "progress",
                json!(interactive && var("CI").is_none() && var("TERM").as_deref() != Some("dumb")),
            ),
            (
                "omit",
                if var("NODE_ENV").as_deref() == Some("production") {
                    json!(["dev"])
                } else {
                    json!([])
                },
            ),
            ("shell", json!(shell)),
            ("editor", json!(editor)),
            ("viewer", json!(if windows { "browser" } else { "man" })),
        ] {
            defaults.insert(key.into(), value);
        }
        if let Some(prefix) = self.get("prefix") {
            defaults.insert(
                "global-ignore-file".into(),
                json!(Path::new(prefix).join("etc/npmignore")),
            );
        }
        if let Some(home) = self
            .layers
            .get(&Source::Default)
            .and_then(|d| d.get("userconfig"))
            .and_then(|v| v.first())
            .and_then(|p| Path::new(p).parent())
        {
            for key in ["init.module", "init-module"] {
                defaults.insert(key.into(), json!(home.join(".npm-init.js")));
            }
        }
        let mut layers = BTreeMap::new();
        for (&source, layer) in &self.layers {
            let mut values = BTreeMap::new();
            for (key, items) in layer {
                let prototype = defaults.get(key.as_str());
                let value = match items.as_slice() {
                    _ if prototype.is_some_and(Value::is_array) => json!(items),
                    [v] if v == "true" || v == "false" => json!(v == "true"),
                    [v] if v == "null" => Value::Null,
                    [v] if prototype.is_some_and(Value::is_number)
                        || matches!(
                            key.as_str(),
                            "depth"
                                | "which"
                                | "cache-max"
                                | "lockfile-version"
                                | "min-release-age"
                                | "expect-result-count"
                        ) =>
                    {
                        v.parse::<i64>().map_or_else(|_| json!(v), |n| json!(n))
                    }
                    [v] => json!(v),
                    _ => json!(items),
                };
                values.insert(key.clone(), value);
            }
            layers.insert(source, values);
        }
        let mut base = layers.remove(&Source::Default).unwrap_or_default();
        defaults.append(&mut base);
        layers.insert(Source::Default, defaults);
        layers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn definitions_cover_every_option_without_implying_explicit_inputs() {
        let temp = tempfile::tempdir().unwrap();
        let env = BTreeMap::from([
            ("HOME".into(), temp.path().display().to_string()),
            ("PREFIX".into(), temp.path().display().to_string()),
        ]);
        let cfg = Config::load_from(temp.path(), &env, &BTreeMap::new(), None).unwrap();
        let layers = cfg.display_layers();
        let defaults = &layers[&Source::Default];
        for (key, _) in include!("definitions.in") {
            assert!(defaults.contains_key(key), "{key}");
        }
        assert_eq!(cfg.source("registry"), Some(Source::Default));
        for key in [
            "provenance",
            "audit-level",
            "allow-remote",
            "allow-git",
            "password",
            "_auth",
            "scope",
        ] {
            assert_eq!(cfg.get(key), None);
        }
    }
}
