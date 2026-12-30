//! Display values from @npmcli/config/lib/definitions/definitions.js. Keep the
//! presentation layer separate from runtime overrides. In particular, omitted
//! credentials, registries and policy switches must never become CLI choices.
use crate::{Config, Env, Layer, Source};
use serde_json::{Value, json};
use std::{collections::BTreeMap, io::IsTerminal, path::Path};

// Keep only the environment inputs needed by the display layer. In
// particular never retain the caller's full environment or credentials.
pub(crate) fn display_env(env: &Env, windows: bool) -> Env {
    let lookup = |key: &str| {
        env.get(key).or_else(|| {
            if windows {
                env.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(key))
                    .map(|(_, v)| v)
            } else {
                None
            }
        })
    };
    let mut filtered = Env::new();
    for key in [
        "EDITOR",
        "VISUAL",
        "SYSTEMROOT",
        "ComSpec",
        "SHELL",
        "LC_ALL",
        "LC_CTYPE",
        "LANG",
        "NO_COLOR",
        "NODE_ENV",
        "TERM",
    ] {
        if let Some(value) = lookup(key).filter(|s| !s.is_empty()) {
            filtered.insert(key.to_owned(), value.clone());
        }
    }
    // Keep only ci-info's decision, never runner identifiers or URLs.
    if crate::ci_info::detect(|key| lookup(key).cloned()).active {
        filtered.insert("CI".into(), "true".into());
    }
    filtered
}

pub(crate) fn cache_path(env: &Env, home: &Path, windows: bool) -> std::path::PathBuf {
    if windows {
        env.get("LOCALAPPDATA")
            .filter(|value| !value.is_empty())
            .map(Path::new)
            .unwrap_or(home)
            .join("npm-cache")
    } else {
        home.join(".npm")
    }
}

fn color_default(env: &Env) -> bool {
    matches!(
        env.get("NO_COLOR").map(String::as_str),
        None | Some("" | "0")
    )
}

fn unicode_default(env: &Env) -> bool {
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
        .into_iter()
        .find_map(|key| env.get(key).filter(|value| !value.is_empty()))
        .map(|value| value.to_ascii_lowercase())
        .unwrap_or_default();
    locale.ends_with("utf8") || locale.ends_with("utf-8")
}

fn dynamic_defaults(
    env: &Env,
    windows: bool,
    stdout: bool,
    stderr: bool,
) -> BTreeMap<String, Value> {
    let var = |key: &str| env.get(key).map(String::as_str);
    let shell = if windows {
        var("ComSpec").unwrap_or("cmd")
    } else {
        var("SHELL").unwrap_or("sh")
    };
    let editor = var("EDITOR")
        .or_else(|| var("VISUAL"))
        .map(String::from)
        .unwrap_or_else(|| {
            if windows {
                var("SYSTEMROOT")
                    .map(|root| format!(r"{root}\notepad.exe"))
                    .unwrap_or_else(|| "notepad.exe".into())
            } else {
                "vi".into()
            }
        });
    let ci = var("CI").is_some_and(|value| !value.is_empty() && value != "false");
    BTreeMap::from([
        ("color".into(), json!(color_default(env))),
        ("unicode".into(), json!(unicode_default(env))),
        (
            "progress".into(),
            json!(stdout && stderr && !ci && var("TERM") != Some("dumb")),
        ),
        (
            "omit".into(),
            if var("NODE_ENV") == Some("production") {
                json!(["dev"])
            } else {
                json!([])
            },
        ),
        ("shell".into(), json!(shell)),
        ("editor".into(), json!(editor)),
        (
            "viewer".into(),
            json!(if windows { "browser" } else { "man" }),
        ),
    ])
}

const POLICY_KEYS: [&str; 4] = ["allow-directory", "allow-file", "allow-git", "allow-remote"];
const POLICY_VALUES: [&str; 3] = ["all", "none", "root"];
pub(crate) fn valid_policy(key: &str, value: &str) -> bool {
    !POLICY_KEYS.contains(&key) || POLICY_VALUES.contains(&value)
}

pub(crate) fn validate_policies(layer: &mut Layer, source: Source) -> std::io::Result<()> {
    for key in POLICY_KEYS {
        if let Some(values) = layer.get(key)
            && (values.len() != 1 || !valid_policy(key, &values[0]))
        {
            let message = format!("invalid config {key}: expected all, none, or root");
            // Do not print an invalid value: it could be an expanded secret.
            if source == Source::Cli {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    message,
                ));
            }
            eprintln!("mod warn {message}");
            layer.remove(key);
        }
    }
    Ok(())
}

fn decode_literal(literal: &crate::IniLiterals, items: &[String]) -> Value {
    let mut entries = items.iter().cloned().map(Value::String).collect::<Vec<_>>();
    for &index in &literal.indexes {
        if let Some(value) = entries.get_mut(index) {
            *value = match value.as_str() {
                Some("true") => Value::Bool(true),
                Some("false") => Value::Bool(false),
                Some("null") => Value::Null,
                Some(raw) => match serde_json::from_str(raw) {
                    Ok(Value::Number(n)) => Value::Number(n),
                    _ => continue,
                },
                None => continue,
            };
        }
    }
    if literal.array {
        Value::Array(entries)
    } else {
        entries.pop().unwrap_or(Value::Null)
    }
}

impl Config {
    /// Resolve color for a single stream without flattening registry settings.
    pub fn color_for_tty(&self, terminal: bool) -> bool {
        match self.get("color") {
            Some("always") => true,
            Some(value) => value == "true" && terminal,
            None => color_default(&self.display_env) && terminal,
        }
    }

    /// Honor explicit overrides before npm's locale-derived Unicode default.
    pub fn unicode(&self) -> bool {
        self.get("unicode").map_or_else(
            || unicode_default(&self.display_env),
            |value| value == "true",
        )
    }

    pub fn path(&self, source: Source) -> Option<&Path> {
        self.paths.get(&source).map(|p| p.as_path())
    }

    /// A typed INI literal bypasses array conversion. Preserve its scalar
    /// or bracketed shape without materializing unrelated config values.
    pub fn dependency_list_literal(&self, source: Source, key: &str) -> Option<Value> {
        if !matches!(key, "include" | "omit") {
            return None;
        }
        let literal = self.ini_literals.get(&source)?.get(key)?;
        Some(decode_literal(literal, self.get_all_at(source, key)))
    }

    pub fn display_layers(&self) -> BTreeMap<Source, BTreeMap<String, Value>> {
        let mut defaults: BTreeMap<String, Value> =
            serde_json::from_str(include_str!("defaults.json"))
                .expect("checked-in npm definitions");
        if let Some(path) = self.node_bin.as_deref().and_then(crate::node_gyp_from_bin) {
            defaults.insert("node-gyp".into(), json!(path.to_string_lossy()));
        }
        defaults.extend(dynamic_defaults(
            &self.display_env,
            cfg!(windows),
            std::io::stdout().is_terminal(),
            std::io::stderr().is_terminal(),
        ));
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
            let literals = self.ini_literals.get(&source);
            let mut values = BTreeMap::new();
            for (key, items) in layer {
                let prototype = defaults.get(key.as_str());
                if let Some(literal) = literals.and_then(|keys| keys.get(key)) {
                    let value = decode_literal(literal, items);
                    values.insert(key.clone(), value);
                    continue;
                }
                let value = match items.as_slice() {
                    _ if crate::typed_field::npm_array(key)
                        || prototype.is_some_and(Value::is_array) =>
                    {
                        json!(items)
                    }
                    [v] if crate::typed_field::npm_string(key)
                        || (source == Source::Cli && key == "replace-registry-host") =>
                    {
                        json!(v)
                    }
                    [v] if v == "true" || v == "false" => json!(v == "true"),
                    [v] if v == "null" => Value::Null,
                    [v] if prototype.is_some_and(Value::is_number)
                        || crate::typed_field::npm_number(key) =>
                    {
                        crate::typed_field::number(v).map_or_else(|| json!(v), Value::Number)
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
    fn color_for_tty_tracks_layered_display_defaults_and_overrides() {
        let temp = tempfile::tempdir().unwrap();
        for (no_color, arg, tty, pipe) in [
            (None, None, true, false),
            (Some(""), None, true, false),
            (Some("0"), None, true, false),
            (Some("1"), None, false, false),
            (Some("yes"), Some("true"), true, false),
            (Some("1"), Some("always"), true, true),
            (Some("0"), Some("false"), false, false),
        ] {
            let mut env = Env::from([
                ("HOME".into(), temp.path().display().to_string()),
                ("PREFIX".into(), temp.path().display().to_string()),
            ]);
            if let Some(value) = no_color {
                env.insert("NO_COLOR".into(), value.into());
            }
            let mut cli = Env::new();
            if let Some(value) = arg {
                cli.insert("color".into(), value.into());
            }
            let cfg = Config::load_from(temp.path(), &env, &cli, None).unwrap();
            assert_eq!(cfg.color_for_tty(true), tty);
            assert_eq!(cfg.color_for_tty(false), pipe);
            let flat = cfg.flat_at(0);
            assert_eq!(
                flat["color"],
                cfg.color_for_tty(std::io::stdout().is_terminal())
            );
            assert_eq!(
                flat["logColor"],
                cfg.color_for_tty(std::io::stderr().is_terminal())
            );
        }
    }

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

#[cfg(test)]
mod environment {
    use super::*;
    #[test]
    fn editor() {
        let mut env = Env::from([
            ("EDITOR".into(), "vim".into()),
            ("VISUAL".into(), "mate".into()),
            ("SYSTEMROOT".into(), r"C:\Windows".into()),
        ]);
        let value =
            |env: &Env, windows| dynamic_defaults(env, windows, false, false)["editor"].clone();
        assert_eq!(value(&env, false), "vim");
        env.remove("EDITOR");
        assert_eq!(value(&env, false), "mate");
        env.remove("VISUAL");
        assert_eq!(value(&env, true), r"C:\Windows\notepad.exe");
        assert_eq!(value(&env, false), "vi");
    }
    #[test]
    fn shell() {
        let env = Env::from([
            ("COMSPEC".into(), "command.com".into()),
            ("SHELL".into(), "/usr/local/bin/bash".into()),
        ]);
        for (windows, shell, default) in [
            (true, "command.com", "cmd"),
            (false, "/usr/local/bin/bash", "sh"),
        ] {
            assert_eq!(
                dynamic_defaults(&display_env(&env, windows), windows, false, false)["shell"],
                shell
            );
            assert_eq!(
                dynamic_defaults(&Env::new(), windows, false, false)["shell"],
                default
            );
        }
    }
    #[test]
    fn locales() {
        let mut env = Env::from([
            ("LANG".into(), "Unicode utf-8".into()),
            ("LC_CTYPE".into(), "UTF-8".into()),
            ("LC_ALL".into(), "utf8".into()),
        ]);
        for key in ["LC_ALL", "LC_CTYPE", "LANG"] {
            assert_eq!(dynamic_defaults(&env, false, false, false)["unicode"], true);
            env.insert(key.into(), "ISO-8859-1".into());
            assert_eq!(
                dynamic_defaults(&env, false, false, false)["unicode"],
                false
            );
            env.remove(key);
        }
    }
    #[test]
    fn locales_skip_empty_values_and_require_a_utf8_suffix() {
        let mut env = Env::from([
            ("LANG".into(), "en_US.UTF-8".into()),
            ("LC_CTYPE".into(), String::new()),
            ("LC_ALL".into(), String::new()),
        ]);
        assert!(unicode_default(&env));
        for locale in ["UTF-16", "en_US.UTF-8@variant"] {
            env.insert("LC_CTYPE".into(), locale.into());
            assert!(!unicode_default(&env));
        }
    }

    // npm/cli 7acc3775 workspaces/config/test/definitions/definitions.js
    // "progress" / "default value consistency" uses ci-info.isCI.
    #[test]
    fn progress_defaults_use_runner_markers_and_respect_the_ci_override() {
        for (key, value, windows, enabled) in [
            ("BUILD_NUMBER", "42", false, false),
            ("CIRCLECI", "true", false, false),
            ("TEAMCITY_VERSION", "", false, true),
            ("JENKINS_URL", "test", false, true),
            ("gitlab_ci", "true", false, true),
            ("gitlab_ci", "true", true, false),
        ] {
            let mut env = Env::from([(key.into(), value.into())]);
            let progress = |env: &Env| {
                let display = display_env(env, windows);
                assert!(!display.contains_key(key));
                dynamic_defaults(&display, windows, true, true)["progress"].clone()
            };
            assert_eq!(progress(&env), enabled, "{key}");
            env.insert("CI".into(), "false".into());
            assert_eq!(progress(&env), true);
        }
    }

    #[test]
    fn progress_defaults() {
        for (stdout, stderr, term, ci, expected) in [
            (true, true, "xterm", false, true),
            (false, false, "xterm", false, false),
            (true, true, "dumb", false, false),
            (false, true, "xterm", false, false),
            (true, true, "xterm", true, false),
        ] {
            let env = Env::from([("TERM".into(), term.into()), ("CI".into(), ci.to_string())]);
            assert_eq!(
                dynamic_defaults(&env, false, stdout, stderr)["progress"],
                expected
            );
        }
    }
}

// npm/cli 7acc3775 workspaces/config/test/definitions/definitions.js
// "cache", including the third directory in definitions.js cache.flatten.
#[test]
fn cache() {
    let home = Path::new("~");
    let env = Env::from([("LOCALAPPDATA".into(), "app/data/local".into())]);
    assert_eq!(
        cache_path(&env, home, true),
        Path::new("app/data/local/npm-cache")
    );
    assert_eq!(
        cache_path(&Env::new(), home, true),
        Path::new("~/npm-cache")
    );
    assert_eq!(cache_path(&env, home, false), Path::new("~/.npm"));
    let mut flat = serde_json::Map::new();
    for (dir, expected) in [
        ("/some/cache/value", "/some/cache/value"),
        ("override", "override"),
        ("./a//b/../cache/", "a/cache"),
        ("../a/../cache", "../cache"),
        ("a/..", ""),
    ] {
        let mut input = serde_json::Map::from_iter([("cache".into(), json!(dir))]);
        crate::flatten(&mut input, &mut flat);
        let root: std::path::PathBuf = Path::new(expected).components().collect();
        assert_eq!(flat["cache"], json!(root.join("_cacache")));
        assert_eq!(flat["npxCache"], json!(root.join("_npx")));
        assert_eq!(flat["tufCache"], json!(root.join("_tuf")));
    }
}
