//! Rust port of @npmcli/config. The caller provides a resolved project root.
mod auth_repair;
pub use auth_repair::PlaceholderRepair;
mod basic_auth;
pub use basic_auth::{BasicCredentials, RegistryCredentials};
pub mod ci_info;
pub mod definition;
mod definitions;
mod diagnostics;
pub use diagnostics::{Diagnostics, Origin, Unknown, expand_cli_group, normalize_cli_flag};
mod flatten;
pub use flatten::{flatten, search_pairs};
mod env_replace;
mod loader;
pub use loader::{ConfigLoader, ReadDiagnostic};
pub mod oidc;
mod save;
mod set_envs;
mod sources;
pub mod type_defs;
pub mod type_description;
pub mod typed_field;
mod user_agent;
pub mod validation;
mod workspace;
pub use save::valid_option;
pub use set_envs::Executables;
pub use user_agent::Runtime;
mod nerf_dart;
mod parse_field;
pub use env_replace::env_replace;
pub use nerf_dart::nerf_dart;
use parse_field::{parse_field, unquote};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs, io,
    path::{Path, PathBuf},
};
pub type Error = io::Error;
type Env = BTreeMap<String, String>;
type Layer = BTreeMap<String, Vec<String>>;
const REGISTRY: &str = "https://registry.npmjs.org/";

#[derive(Clone, Copy, Debug, Ord, PartialOrd, Eq, PartialEq)]
pub enum Source {
    Default,
    Builtin,
    Global,
    User,
    Project,
    Environment,
    Cli,
}

// Keep only the positions of typed INI literals. An unbracketed
// literal bypasses list conversion even for options declared as arrays.
#[derive(Clone, Default)]
struct IniLiterals {
    array: bool,
    indexes: BTreeSet<usize>,
}

#[derive(Clone, Default)]
pub struct Config {
    session: std::sync::Arc<()>,
    display_env: Env,
    launcher_node: Option<String>,
    registry_user_agent: Option<String>,
    node_bin: Option<PathBuf>,
    layers: BTreeMap<Source, Layer>,
    paths: BTreeMap<Source, PathBuf>,
    file_key_order: BTreeMap<Source, Vec<String>>,
    ini_literals: BTreeMap<Source, BTreeMap<String, IniLiterals>>,
    invalid_project_prefix: bool,
    discovery_messages: Vec<String>,
    project_skip: Option<&'static str>,
    interpolated: BTreeSet<String>,
    unresolved_user_auth: Option<String>,
}
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("sources", &self.layers.keys())
            .finish_non_exhaustive()
    }
}

fn is_config_name(name: &str) -> bool {
    name.get(..11)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("npm_config_"))
}

/// Map a process environment name to npm's configuration key.
pub fn environment_key(name: &str) -> Option<String> {
    if !is_config_name(name) {
        return None;
    }
    let raw = &name[11..];
    if raw.starts_with("//") {
        return Some(raw.to_owned());
    }
    Some(
        raw.chars()
            .enumerate()
            .map(|(i, c)| {
                if i > 0 && c == '_' {
                    '-'
                } else {
                    c.to_ascii_lowercase()
                }
            })
            .collect(),
    )
}

// npm visits process.env in insertion order. Preserve the original names for
// variable interpolation even when two names resolve to the same npm key.
struct Environment<'a> {
    raw: &'a Env,
    order: &'a [String],
}

impl<'a> From<&'a Env> for Environment<'a> {
    fn from(raw: &'a Env) -> Self {
        Self { raw, order: &[] }
    }
}

fn load_env(input: Environment<'_>) -> Env {
    let mut map = Env::new();
    let mut apply = |name: &str, v: &str| {
        if !v.is_empty()
            && let Some(key) = environment_key(name)
        {
            map.insert(key, v.to_owned());
        }
    };
    let mut seen = BTreeSet::new();
    for name in input.order {
        seen.insert(name.as_str());
        if let Some(value) = input.raw.get(name) {
            apply(name, value);
        }
    }
    // Explicit maps and keys added to ConfigLoader.env after capture.
    for (name, value) in input.raw {
        if is_config_name(name) && !seen.contains(name.as_str()) {
            apply(name, value);
        }
    }
    map
}

/// Validate the version advertised by the JS launcher, independent of npmrc.
pub fn valid_launcher_node(version: &str) -> bool {
    version.len() <= 64
        && version.starts_with('v')
        && version.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
}

fn node_bin(path: &std::ffi::OsStr) -> Option<PathBuf> {
    let node = if cfg!(windows) { "node.exe" } else { "node" };
    env::split_paths(path).find(|dir| dir.is_absolute() && dir.join(node).is_file())
}

/// Find node-gyp without invoking npm. Prefer npm's bundled dependency
/// next to the configured Node installation, then a standalone install.
pub fn node_gyp(path: &std::ffi::OsStr) -> Option<PathBuf> {
    node_gyp_from_bin(&node_bin(path)?)
}

fn node_gyp_from_bin(bin: &Path) -> Option<PathBuf> {
    let relative = "node-gyp/bin/node-gyp.js";
    let modules = if cfg!(windows) {
        bin.join("node_modules")
    } else {
        bin.parent().unwrap_or(bin).join("lib/node_modules")
    };
    let bundled = [
        modules.join("npm/node_modules").join(relative),
        modules.join(relative),
    ]
    .into_iter()
    .find(|candidate| candidate.is_file());
    if cfg!(unix)
        && bundled.is_none()
        && let Ok(target) = bin.join("node-gyp").canonicalize()
        && target.ends_with("node-gyp.js")
        && target.is_file()
    {
        return Some(target);
    }
    bundled
}

fn prefix_from_node(node: Option<PathBuf>, env: &Env, windows: bool) -> PathBuf {
    let prefix = node
        .map(|mut p| {
            if !windows {
                p.pop();
            }
            p
        })
        .unwrap_or_else(|| PathBuf::from("/usr/local"));
    if !windows && let Some(dest) = env.get("DESTDIR") {
        return Path::new(dest).join(prefix.strip_prefix("/").unwrap_or(&prefix));
    }
    prefix
}
impl Config {
    pub fn load(root: &Path) -> Result<Self, Error> {
        Self::load_with_cli(root, &Env::new())
    }
    pub fn load_with_cli(root: &Path, cli: &Env) -> Result<Self, Error> {
        let (env, order) = loader::process_env();
        let input = Environment {
            raw: &env,
            order: &order,
        };
        Self::load_inner(root, input, cli, None, None)
    }
    /// Preserve the declaration order of order-sensitive CLI fields. The
    /// map still supplies the final value when an option occurs repeatedly.
    pub fn load_with_cli_order(root: &Path, cli: &Env, keys: &[&str]) -> Result<Self, Error> {
        let mut cfg = Self::load_with_cli(root, cli)?;
        if !keys.is_empty() {
            let order = cfg.file_key_order.entry(Source::Cli).or_default();
            for &key in keys {
                if cli.contains_key(key) && !order.iter().any(|name| name == key) {
                    order.push(key.to_owned());
                }
            }
        }
        Ok(cfg)
    }

    pub fn load_from(
        root: &Path,
        env: &Env,
        cli: &Env,
        builtin: Option<&Path>,
    ) -> Result<Self, Error> {
        Self::load_inner(root, env.into(), cli, builtin, None)
    }
    // Load environment-derived defaults exactly once before reading npmrc.
    // A second pass must not overwrite the workspace prefix or global paths.
    fn load_defaults(&mut self, env: &Env, home: &Path) -> io::Result<()> {
        if self.layers.contains_key(&Source::Default) {
            return Err(io::Error::other(
                "cannot load default global prefix more than once",
            ));
        }
        let cache = definitions::cache_path(env, home, cfg!(windows));
        let node_bin = env
            .get("PATH")
            .or_else(|| cfg!(windows).then(|| env.get("Path")).flatten())
            .and_then(|path| node_bin(path.as_ref()));
        let prefix = env
            .get("PREFIX")
            .map(PathBuf::from)
            .unwrap_or_else(|| prefix_from_node(node_bin.clone(), env, cfg!(windows)));
        self.display_env = definitions::display_env(env, cfg!(windows));
        self.node_bin = node_bin;
        self.launcher_node = env
            .get("MODPKG_LAUNCHER_NODE_VERSION")
            .filter(|v| valid_launcher_node(v))
            .cloned();
        let defaults = Layer::from([
            ("registry".into(), vec![REGISTRY.into()]),
            ("offline".into(), vec!["false".into()]),
            ("umask".into(), vec!["0".into()]),
            ("cache".into(), vec![cache.to_string_lossy().into_owned()]),
            ("prefix".into(), vec![prefix.to_string_lossy().into_owned()]),
            (
                "userconfig".into(),
                vec![home.join(".npmrc").to_string_lossy().into_owned()],
            ),
            (
                "globalconfig".into(),
                vec![
                    prefix
                        .join("etc")
                        .join("npmrc")
                        .to_string_lossy()
                        .into_owned(),
                ],
            ),
        ]);
        self.layers.insert(Source::Default, defaults);
        Ok(())
    }

    fn load_inner(
        root: &Path,
        input: Environment<'_>,
        cli: &Env,
        builtin: Option<&Path>,
        discover: Option<workspace::Discovery<'_>>,
    ) -> Result<Self, Error> {
        Self::load_with_reader(root, input, cli, builtin, discover, &mut |_, path| {
            fs::read_to_string(path)
        })
    }

    fn load_with_reader(
        root: &Path,
        input: Environment<'_>,
        cli: &Env,
        builtin: Option<&Path>,
        discover: Option<workspace::Discovery<'_>>,
        read: &mut loader::Reader<'_>,
    ) -> Result<Self, Error> {
        let env = input.raw;
        let cwd = std::path::absolute(root)?;
        let home = env
            .get("HOME")
            .or_else(|| env.get("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| cwd.clone());
        let mut config = Self::default();
        config.load_defaults(env, &home)?;
        let parse = |k: &str, v: &str| parse_field(k, v, env, &home, &cwd);
        if let Some(path) = builtin {
            config.paths.insert(Source::Builtin, path.to_path_buf());
            config.load_file(Source::Builtin, path, env, parse, read)?;
        }
        for (source, values) in [(Source::Cli, cli), (Source::Environment, &load_env(input))] {
            config.interpolated.extend(
                values
                    .iter()
                    .filter(|(_, v)| v.contains("${"))
                    .map(|(key, _)| key.clone()),
            );
            let layer = values
                .iter()
                .map(|(key, raw)| {
                    // parse-field.js splits only list-valued environment fields.
                    // The CLI already serializes repeated arguments separately.
                    let from_env = source == Source::Environment;
                    let fields = if !from_env
                        && typed_field::nullable_path(key)
                        && matches!(raw.as_str(), "null" | "false")
                    {
                        // nopt resolves [null, path] before parse-field.js.
                        // Environment values still use the ordinary path parser.
                        vec!["null".to_owned()]
                    } else if !from_env
                        && raw.is_empty()
                        && matches!(key.as_str(), "omit" | "include")
                    {
                        // nopt drops invalid members. An explicitly empty list
                        // overrides a lower layer but compares equal to [].
                        Vec::new()
                    } else if from_env && !typed_field::npm_array(key) {
                        vec![parse(key, raw)]
                    } else {
                        let value = if from_env {
                            raw.trim_matches(typed_field::js_space)
                        } else {
                            raw.as_str()
                        };
                        value.split("\n\n").map(|v| parse(key, v)).collect()
                    };
                    (key.clone(), fields)
                })
                .collect();
            config.insert_layer(source, layer)?;
        }
        let project = match discover {
            Some(options) => config.discover_prefix(&cwd, options)?.join(".npmrc"),
            None => cwd.join(".npmrc"),
        };
        config.paths.insert(Source::Project, project.clone());
        if config.get("global") == Some("true") || config.get("location") == Some("global") {
            config.project_skip = Some("(global mode enabled, ignored)");
        } else if config.get("userconfig").map(Path::new) == Some(&project) {
            config.project_skip = Some("(same as \"user\" config, ignored)");
        } else {
            config.load_file(Source::Project, &project, env, parse, read)?;
        }
        let user = PathBuf::from(config.get("userconfig").unwrap());
        config.paths.insert(Source::User, user.clone());
        config.load_file(Source::User, &user, env, parse, read)?;
        let global = if config.source("globalconfig") == Some(Source::Default) {
            PathBuf::from(config.get("prefix").unwrap())
                .join("etc")
                .join("npmrc")
        } else {
            PathBuf::from(config.get("globalconfig").unwrap())
        };
        config.paths.insert(Source::Global, global.clone());
        config.load_file(Source::Global, &global, env, parse, read)?;
        // npm's default getter follows prefix. Keep an explicit globalconfig
        // separate so set-envs exports the override to lifecycle processes.
        let etc = Path::new(config.get("prefix").unwrap()).join("etc");
        config.layers.get_mut(&Source::Default).unwrap().insert(
            "globalconfig".into(),
            vec![etc.join("npmrc").display().to_string()],
        );
        let ignore_file = etc.join("npmignore");
        config.layers.get_mut(&Source::Default).unwrap().insert(
            "global-ignore-file".into(),
            vec![ignore_file.display().to_string()],
        );
        if config.interpolated.contains("prefix") {
            config
                .interpolated
                .extend(["globalconfig".into(), "global-ignore-file".into()]);
        }
        Ok(config)
    }
    fn load_file(
        &mut self,
        source: Source,
        path: &Path,
        env: &Env,
        parse: impl Fn(&str, &str) -> String,
        read: &mut loader::Reader<'_>,
    ) -> Result<(), Error> {
        self.check_file_source(source, path)?;
        let raw = match read(source, path) {
            Ok(s) => s,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        let mut layer = Layer::new();
        let mut arrays = BTreeSet::new();
        let mut literals = BTreeMap::<String, IniLiterals>::new();
        for line in raw.lines().map(str::trim) {
            if line.is_empty() || line.starts_with(['#', ';']) {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                break;
            }
            let (raw_key, val) = line.split_once('=').unwrap_or((line, "true"));
            let key = env_replace(&unquote(raw_key), env);
            let key = if let Some(k) = key.strip_suffix("[]") {
                arrays.insert(k.to_owned());
                k.to_owned()
            } else {
                key
            };
            if key == "__proto__" || key.is_empty() {
                continue;
            }
            if source == Source::Project && key == "prefix" {
                self.invalid_project_prefix = true;
            }
            // A checkout must not redirect writes to the user's configuration.
            if source == Source::Project
                && matches!(
                    key.as_str(),
                    "prefix" | "userconfig" | "globalconfig" | "location" | "global"
                )
            {
                continue;
            }
            if raw_key.contains("${") || val.contains("${") {
                self.interpolated.insert(key.clone());
            }
            if !layer.contains_key(&key) {
                self.file_key_order
                    .entry(source)
                    .or_default()
                    .push(key.clone());
            }
            if source == Source::User && key == "_auth" {
                self.unresolved_user_auth = if raw_key.trim() == "_auth" {
                    env_replace::unresolved_variable(val.trim(), env)
                } else {
                    None
                };
            }
            // Decode before parseField trims strings or expands variables.
            let decoded = unquote(val);
            let array = arrays.contains(&key);
            let literal = parse_field::is_ini_literal(val, &decoded);
            if !array {
                literals.remove(&key);
            }
            if literal {
                let entry = literals.entry(key.clone()).or_default();
                entry.array = array;
                let index = if array {
                    layer.get(&key).map_or(0, Vec::len)
                } else {
                    0
                };
                entry.indexes.insert(index);
            } else if array && let Some(entry) = literals.get_mut(&key) {
                // ini.decode promotes an earlier scalar on seeing key[].
                entry.array = true;
            }
            let value = parse(&key, &decoded);
            if array {
                layer.entry(key).or_default().push(value);
            } else {
                layer.insert(key, vec![value]);
            }
        }
        if !literals.is_empty() {
            self.ini_literals.insert(source, literals);
        }
        self.insert_layer(source, layer)
    }
    /// Distinguish an unknown key from a config that has not been loaded.
    pub fn find(&self, key: &str) -> io::Result<Option<Source>> {
        if !self.layers.contains_key(&Source::Default) {
            return Err(io::Error::other("call config.load() before reading values"));
        }
        Ok(self.source(key))
    }

    pub fn source(&self, key: &str) -> Option<Source> {
        self.layers
            .iter()
            .rev()
            .find_map(|(source, values)| values.contains_key(key).then_some(*source))
    }
    /// Names in first-declaration order, including overridden entries.
    pub fn file_keys(&self, source: Source) -> impl Iterator<Item = &str> {
        self.file_key_order
            .get(&source)
            .into_iter()
            .flatten()
            .map(String::as_str)
    }

    /// Public definition names only. Never enumerate values, registry scopes
    /// or project-specific configuration when completing command arguments.
    pub fn definition_names() -> impl Iterator<Item = &'static str> {
        save::DEFINITIONS.iter().map(|(name, _)| *name)
    }

    /// Read only the named layer, before applying the normal precedence chain.
    pub fn get_all_at(&self, source: Source, key: &str) -> &[String] {
        self.layers
            .get(&source)
            .and_then(|layer| layer.get(key))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    /// npm flattens save-exact and save-prefix together for each layer.
    /// Disabling exact saves alone does not restore a lower prefix after
    /// a previous layer has replaced it with the empty string.
    pub fn flat_save_prefix(&self) -> &str {
        let mut prefix = "^";
        let mut exact = false;
        for layer in self.layers.values() {
            let last = |key: &str| layer.get(key).and_then(|values| values.last());
            if let Some(value) = last("save-exact") {
                exact = value == "true";
            }
            if exact {
                prefix = "";
            } else if let Some(value) = last("save-prefix") {
                prefix = value;
            }
        }
        prefix
    }

    /// npm passes flattened options to Arborist separately from selecting
    /// the prefix. A location of global sets the flag while flattening each
    /// layer. A later local location changes the prefix but does not undo
    /// the flag unless that layer also supplies an explicit global=false.
    pub fn flat_global(&self) -> bool {
        let mut global = false;
        for layer in self.layers.values() {
            if let Some(value) = layer.get("global").and_then(|values| values.last()) {
                global = value == "true";
            }
            if layer
                .get("location")
                .and_then(|values| values.last())
                .is_some_and(|value| value == "global")
            {
                global = true;
            }
        }
        global
    }

    pub fn get_all(&self, key: &str) -> &[String] {
        self.layers
            .values()
            .rev()
            .find_map(|values| values.get(key))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    /// Runtime advertised by the JS launcher. Never read this from project config.
    pub fn launcher_node(&self) -> Option<&str> {
        self.launcher_node.as_deref()
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.get_all(key).last().map(String::as_str)
    }
    /// A null or empty shell selects run-script's platform default. Keep
    /// those values distinct in the config layers for child exports.
    pub fn script_shell(&self) -> Option<&str> {
        self.get("script-shell")
            .filter(|s| !s.is_empty() && *s != "null")
    }

    /// Adapt only command defaults. Explicit settings, including builtin
    /// npmrc values, retain their original layer and precedence.
    pub fn arborist_defaults(&mut self, local_package: bool, warn: impl FnOnce(&str)) {
        let global_flag = self.get("global") == Some("true");
        let global = global_flag || self.get("location") == Some("global");
        let project = self.get("location") == Some("project")
            || (matches!(self.source("location"), None | Some(Source::Default))
                && !global_flag
                && local_package);
        if matches!(self.source("audit"), None | Some(Source::Default)) {
            self.layers
                .entry(Source::Default)
                .or_default()
                .insert("audit".into(), vec![(project && !global).to_string()]);
        } else if global && self.get("audit") == Some("true") {
            warn("config includes both --global and --audit, which is currently unsupported.");
        }
    }

    pub fn registry_for(&self, package: &str) -> &str {
        let scope = package
            .strip_prefix('@')
            .and_then(|p| p.split_once('/'))
            .map(|(s, _)| s)
            .or_else(|| self.get("scope").map(|s| s.trim_start_matches('@')));
        scope
            .and_then(|s| self.get(&format!("@{s}:registry")))
            .or_else(|| self.get("registry"))
            .unwrap_or(REGISTRY)
    }
    pub fn cache(&self) -> PathBuf {
        Path::new(self.get("cache").unwrap_or(".npm")).join("_cacache")
    }
    /// Identity shared by clones of this immutable configuration. A weak
    /// reference lets a transport drop idle connections after an install.
    pub fn session(&self) -> std::sync::Weak<()> {
        std::sync::Arc::downgrade(&self.session)
    }
    pub fn prefer_offline(&self) -> bool {
        for values in self.layers.values().rev() {
            let value = |key: &str| values.get(key).and_then(|v| v.last()).map(String::as_str);
            let number = |key| value(key).and_then(typed_field::number)?.as_f64();
            if value("prefer-online") == Some("true")
                || number("cache-max").is_some_and(|max| max <= 0.0)
            {
                return false;
            }
            if let Some(flag) = value("prefer-offline") {
                return flag == "true";
            }
            if number("cache-min").is_some_and(|n| n >= 9999.0) {
                return true;
            }
        }
        false
    }
    pub fn offline(&self) -> bool {
        self.get("offline") == Some("true")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Extend npm/cli 7acc3775 workspaces/config/test/parse-field.js with
    // full layer loading, including a scalar containing a blank line.
    #[test]
    fn environment_preserves_multiline_scalars_and_splits_lists() {
        let dir = tempfile::tempdir().unwrap();
        let env = Env::from([
            ("npm_config_message".into(), "  subject\n\nbody  ".into()),
            (
                "npm_config_omit".into(),
                "\u{feff}\n\ndev\n\noptional\n\n\u{feff}".into(),
            ),
            ("npm_config_diff".into(), "\u{85}one\n\ntwo\u{85}".into()),
            ("npm_config_ca".into(), "one\nline\n\ntwo\nlines".into()),
        ]);
        let cfg = Config::load_from(dir.path(), &env, &Env::new(), None).unwrap();
        assert_eq!(cfg.get_all("message"), ["subject\n\nbody"]);
        assert_eq!(cfg.get_all("omit"), ["dev", "optional"]);
        assert_eq!(cfg.get_all("diff"), ["\u{85}one", "two\u{85}"]);
        assert_eq!(cfg.get_all("ca"), ["one\nline", "two\nlines"]);
    }

    #[test]
    fn save_prefix_tracks_flattened_layer_precedence() {
        let mut cfg = Config::default();
        for (source, key, value, expected) in [
            (Source::User, "save-prefix", "~", "~"),
            (Source::Project, "save-exact", "true", ""),
            (Source::Environment, "save-exact", "false", ""),
            (Source::Cli, "save-prefix", "^", "^"),
        ] {
            let layer = Layer::from([(key.into(), vec![value.into()])]);
            cfg.insert_layer(source, layer).unwrap();
            assert_eq!(cfg.flat_save_prefix(), expected);
            assert_eq!(cfg.flat_at(0)["savePrefix"], expected);
        }
    }

    #[test]
    fn inherited_exact_saves_suppress_prefixes_on_later_layers() {
        let mut cfg = Config::default();
        for (source, key, value, expected) in [
            (Source::User, "save-exact", "true", ""),
            (Source::Project, "save-prefix", "~", ""),
            (Source::Environment, "save-exact", "false", ""),
            (Source::Cli, "save-prefix", "^", "^"),
        ] {
            let layer = Layer::from([(key.into(), vec![value.into()])]);
            cfg.insert_layer(source, layer).unwrap();
            assert_eq!(cfg.flat_save_prefix(), expected);
            assert_eq!(cfg.flat_at(0)["savePrefix"], expected);
        }
    }

    #[test]
    fn node_prefix() {
        let env = Env::new();
        let prefix = Path::new("/path/to/nodejs");
        assert_eq!(prefix_from_node(Some(prefix.into()), &env, true), prefix);
        assert_eq!(
            prefix_from_node(Some(prefix.join("bin")), &env, false),
            prefix
        );
        let env = Env::from([("DESTDIR".into(), "/some/dest/dir".into())]);
        assert_eq!(
            prefix_from_node(Some(prefix.join("bin")), &env, false),
            Path::new("/some/dest/dir/path/to/nodejs")
        );
    }

    #[test]
    fn prefix_from_environment() {
        let mut cfg = Config::default();
        let env = Env::from([("PREFIX".into(), "/prefix/env".into())]);
        cfg.load_defaults(&env, Path::new("/home")).unwrap();
        let error = cfg
            .load_defaults(&Env::new(), Path::new("/home"))
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "cannot load default global prefix more than once"
        );
        assert_eq!(cfg.get("prefix"), Some("/prefix/env"));
    }
    // npm/cli 7acc3775 config/lib/parse-field.js converts Number
    // before cache-min and cache-max are flattened by definitions.js.
    #[test]
    fn cache_preferences_recognize_numeric_spelling_across_layers() {
        let mut config = Config::default();
        let min = Layer::from([("cache-min".into(), vec!["9.99925e3".into()])]);
        config.insert_layer(Source::User, min).unwrap();
        assert!(config.prefer_offline());
        let max = Layer::from([("cache-max".into(), vec!["-0.25".into()])]);
        config.insert_layer(Source::Cli, max).unwrap();
        assert!(!config.prefer_offline());
        assert!(!config.offline());
    }

    #[test]
    fn source_chain() {
        // Rust represents npm's prototype chain by ordered layers.
        let mut cfg = Config::default();
        let sources = [
            Source::Cli,
            Source::Environment,
            Source::Project,
            Source::User,
            Source::Global,
            Source::Builtin,
            Source::Default,
        ];
        for source in sources {
            cfg.insert_layer(
                source,
                Layer::from([("tag".into(), vec![format!("{source:?}")])]),
            )
            .unwrap();
        }
        assert!(cfg.layers.keys().copied().rev().eq(sources));
        for source in sources {
            assert_eq!(cfg.source("tag"), Some(source));
            assert_eq!(cfg.get_all("tag"), &cfg.layers[&source]["tag"]);
            cfg.layers.remove(&source);
        }
        assert_eq!(cfg.source("tag"), None);
        assert_eq!(cfg.get("tag"), None);
    }
}

#[cfg(test)]
mod process_order {
    use super::*;

    #[test]
    fn last_nonempty_config_spelling_wins_without_changing_interpolation() {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let mut raw = Env::from([
            ("HOME".into(), home.path().display().to_string()),
            ("npm_config_tag".into(), "lower".into()),
            ("NPM_CONFIG_TAG".into(), "upper".into()),
            ("npm_config_TAG".into(), String::new()),
        ]);
        fs::write(
            root.path().join(".npmrc"),
            "save-prefix=${npm_config_tag}-${NPM_CONFIG_TAG}\n",
        )
        .unwrap();
        let order = [
            "npm_config_tag".into(),
            "NPM_CONFIG_TAG".into(),
            "npm_config_TAG".into(),
        ];
        let check = |raw: &Env, expected: &str| {
            let input = Environment { raw, order: &order };
            let cfg = Config::load_inner(root.path(), input, &Env::new(), None, None).unwrap();
            assert_eq!(cfg.get("tag"), Some(expected));
            assert_eq!(cfg.get("save-prefix"), Some("lower-upper"));
        };
        check(&raw, "upper");
        raw.insert("Npm_Config_Tag".into(), "added".into());
        check(&raw, "added");
    }
}
