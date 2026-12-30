//! Ports of workspaces/config/lib/definitions/{index,definitions}.js.
//! These are typed options for consumers, never a printable config listing.
use serde_json::{Map, Value, json};
use std::{
    io::IsTerminal,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
type Options = Map<String, Value>;

fn camel(key: &str) -> String {
    let mut out = String::new();
    let mut iter = key.chars().peekable();
    while let Some(c) = iter.next() {
        if c == '-' && iter.peek().is_some_and(char::is_ascii_lowercase) {
            out.push(iter.next().unwrap().to_ascii_uppercase());
        } else {
            out.push(c)
        }
    }
    out
}

fn list(raw: &Value) -> Vec<&str> {
    raw.as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(raw))
        .iter()
        .filter_map(Value::as_str)
        .collect()
}
fn comma_list(raw: &Value) -> Vec<&str> {
    split_entries(list(raw))
}
fn split_entries<'a>(entries: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    entries
        .into_iter()
        .flat_map(|s| s.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}
// CLI callers may still serialize repeated flags as a comma-delimited
// string. File and environment layers already contain one value per entry.
// A comma within such an entry is literal, including in invalid settings.
fn dependency_entries(source: crate::Source, entries: &[String]) -> Vec<&str> {
    if source == crate::Source::Cli {
        split_entries(entries.iter().map(String::as_str))
    } else {
        entries.iter().map(String::as_str).collect()
    }
}

fn unique(values: &mut Vec<&str>) {
    let mut seen = std::collections::BTreeSet::new();
    values.retain(|&v| seen.insert(v));
}

// min-release-age-exclude trims each comma-separated pattern before
// discarding empty entries and keeping the first occurrence.
fn release_age_exclusions<'a>(values: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut entries: Vec<_> = values
        .into_iter()
        .flat_map(|s| s.split(','))
        .map(|s| s.trim_matches(crate::typed_field::js_space))
        .filter(|s| !s.is_empty())
        .collect();
    unique(&mut entries);
    entries
}

// npm buildOmitList: --only=prod takes precedence over --no-production,
// then an explicit inclusion overrides all requests to omit dev dependencies.
fn dev_omission(
    only: Option<&str>,
    also: Option<&str>,
    production: Option<bool>,
    dev: Option<bool>,
) -> Option<bool> {
    if dev == Some(true) || also.is_some_and(|s| s.starts_with("dev")) {
        Some(false)
    } else if matches!(only, Some("prod" | "production")) {
        Some(true)
    } else {
        production
    }
}

#[derive(Default)]
struct OmitLists<'a> {
    include: Vec<&'a str>,
    omit: Vec<&'a str>,
    production: bool,
}

impl OmitLists<'_> {
    // buildOmitList adds legacy flags to the arrays before deduplicating
    // and filtering. A higher layer inherits the resulting lists.
    fn apply(&mut self, dev: Option<bool>, optional: Option<bool>) {
        for (kind, decision) in [("dev", dev), ("optional", optional)] {
            match decision {
                Some(true) => self.omit.push(kind),
                Some(false) => self.include.push(kind),
                None => {}
            }
        }
        if self.include.len() > 1 {
            unique(&mut self.include);
        }
        if self.omit.len() > 1 {
            unique(&mut self.omit);
        }
        self.omit.retain(|kind| !self.include.contains(kind));
        self.production |= self.omit.contains(&"dev");
    }
}

fn build_omit(obj: &mut Options, flat: &mut Options) {
    let mut lists = OmitLists {
        omit: obj.get("omit").map(list).unwrap_or_default(),
        include: obj.get("include").map(list).unwrap_or_default(),
        production: false,
    };
    let flag = |key: &str| obj.get(key).and_then(Value::as_bool);
    let only = obj.get("only").and_then(Value::as_str);
    let also = obj.get("also").and_then(Value::as_str);
    lists.apply(
        dev_omission(only, also, flag("production"), flag("dev")),
        flag("optional").map(|enabled| !enabled),
    );
    let (include, omit) = (json!(lists.include), json!(lists.omit));
    obj.insert("include".into(), include);
    obj.insert("omit".into(), omit.clone());
    flat.insert("omit".into(), omit);
}
fn save_type(flat: &mut Options, kind: &str, enabled: bool) {
    let current = flat.get("saveType").and_then(Value::as_str);
    let next = match (enabled, kind, current) {
        (true, "peer", Some("optional" | "peerOptional"))
        | (true, "optional", Some("peer" | "peerOptional")) => "peerOptional",
        (true, _, _) => kind,
        (false, "peer", Some("peerOptional")) => "optional",
        (false, "optional", Some("peerOptional")) => "peer",
        (false, _, Some(v)) if v == kind => {
            flat.remove("saveType");
            return;
        }
        _ => return,
    };
    flat.insert("saveType".into(), json!(next));
}

/// Decode --searchopts for both Config.flat and libnpmsearch. Node's
/// querystring.parse decrements maxKeys on every separator, including
/// empty fields which the form decoder itself skips.
pub fn search_pairs(query: &str) -> url::form_urlencoded::Parse<'_> {
    let limit = query.match_indices('&').nth(999);
    let end = limit.map_or(query.len(), |(i, _)| i);
    url::form_urlencoded::parse(&query.as_bytes()[..end])
}

fn search(flat: &mut Options, key: &str, value: &Value) {
    let search = flat.entry("search").or_insert_with(|| json!({"limit":20}));
    if !search.is_object() {
        *search = json!({"limit":20});
    }
    let field = key.strip_prefix("search").unwrap_or(key);
    if field == "exclude"
        && let Some(text) = value.as_str()
    {
        search[field] = text.to_lowercase().into();
        return;
    }
    if field != "opts" {
        search[field] = value.clone();
        return;
    }
    let mut opts = Options::new();
    for (key, value) in search_pairs(value.as_str().unwrap_or_default()) {
        let value = Value::String(value.into_owned());
        match opts.entry(key.into_owned()).or_insert(Value::Null) {
            v @ Value::Null => *v = value,
            Value::Array(a) => a.push(value),
            v => *v = Value::Array(vec![v.take(), value]),
        }
    }
    // Object.keys on querystring.parse places canonical array indices
    // ahead of ordinary names. Sort only after decoding and grouping so
    // duplicate fields keep their value order.
    let order = |key: &str| {
        if key.starts_with('+') || key.len() > 1 && key.starts_with('0') {
            u32::MAX
        } else {
            key.parse::<u32>().unwrap_or(u32::MAX)
        }
    };
    if !opts.keys().map(|key| order(key)).is_sorted() {
        let mut pairs: Vec<_> = opts.into_iter().collect();
        pairs.sort_by_key(|(key, _)| order(key));
        opts = pairs.into_iter().collect();
    }
    search["opts"] = Value::Object(opts);
}

/// Merge one typed layer into an existing flat option set, from lowest to
/// highest precedence. The caller controls which layers and secrets to pass.
/// This function does not load files or change the process environment.
pub fn flatten(obj: &mut Options, flat: &mut Options) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    flatten_at(obj, flat, now);
}
fn flatten_at(obj: &mut Options, flat: &mut Options, now: i64) {
    flatten_with(
        obj,
        flat,
        std::io::stdout().is_terminal(),
        std::io::stderr().is_terminal(),
        std::env::var("TERM").as_deref() != Ok("dumb"),
        now,
    );
}

impl crate::Config {
    /// npm flattens aliases in first-declaration order. A false value
    /// does not reset a strategy selected by an earlier layer.
    pub fn install_strategy_alias(&self, source: crate::Source) -> Option<&'static str> {
        let enabled = |key| {
            self.get_all_at(source, key)
                .last()
                .is_some_and(|v| v == "true")
        };
        match (enabled("legacy-bundling"), enabled("global-style")) {
            (true, true) => {
                let last = self
                    .file_keys(source)
                    .filter(|key| matches!(*key, "legacy-bundling" | "global-style"))
                    .last();
                Some(if last == Some("global-style") {
                    "shallow"
                } else {
                    "nested"
                })
            }
            (true, false) => Some("nested"),
            (false, true) => Some("shallow"),
            (false, false) => None,
        }
    }

    fn omission_plan(&self) -> OmitLists<'_> {
        let mut lists = OmitLists::default();
        if self
            .display_env
            .get("NODE_ENV")
            .is_some_and(|v| v == "production")
        {
            lists.apply(Some(true), None);
        }
        for (&source, layer) in &self.layers {
            const KEYS: [&str; 7] = [
                "omit",
                "include",
                "only",
                "also",
                "production",
                "dev",
                "optional",
            ];
            if !KEYS.iter().any(|key| layer.contains_key(*key)) {
                continue;
            }
            // Each explicitly assigned list replaces only that list. The
            // sibling list can contain entries derived from earlier flags.
            if let Some(values) = layer.get("include") {
                lists.include = dependency_entries(source, values);
            }
            if let Some(values) = layer.get("omit") {
                lists.omit = dependency_entries(source, values);
            }
            let last = |key: &str| {
                self.layers
                    .range(..=source)
                    .rev()
                    .find_map(|(_, values)| values.get(key))
                    .and_then(|values| values.last())
                    .map(String::as_str)
            };
            let flag = |key| last(key).and_then(|value| value.parse::<bool>().ok());
            lists.apply(
                dev_omission(last("only"), last("also"), flag("production"), flag("dev")),
                flag("optional").map(|enabled| !enabled),
            );
        }
        lists
    }

    /// Once a layer sets NODE_ENV, later --include flags can change the
    /// install plan but do not restore the original environment.
    pub fn lifecycle_production(&self) -> bool {
        self.omission_plan().production
    }

    /// Read all install flags in one pass without flattening registry settings.
    pub fn omitted_dependencies(&self) -> Vec<&str> {
        self.omission_plan().omit
    }

    pub fn dependency_omitted(&self, kind: &str) -> bool {
        self.omitted_dependencies().contains(&kind)
    }

    /// Compile the highest priority repeated flag or npmrc list into unique
    /// patterns. Preserve first appearance, including scoped names and globs.
    pub fn min_release_age_exclude(&self) -> Vec<&str> {
        release_age_exclusions(
            self.get_all("min-release-age-exclude")
                .iter()
                .map(String::as_str),
        )
    }

    /// Resolve the CA bundle explicitly for a consumer that accepts custom
    /// trust settings. Ordinary flattening and config display perform no
    /// certificate I/O. Do not pass this snapshot to a log or child process.
    pub fn flat_with_ca_at(&self, now_millis: i64) -> std::io::Result<Options> {
        use crate::Source;
        use std::io::{Error, ErrorKind};
        let mut flat = self.flat_at(now_millis);
        flat.remove("cafile");
        let ca = self.source("ca");
        let file = self.source("cafile");
        let use_inline = ca.is_some() && ca >= file;
        if ca == Some(Source::Project)
            || self.interpolated("ca")
            || (!use_inline && (file == Some(Source::Project) || self.interpolated("cafile")))
        {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                "custom CA requires a trusted configuration source",
            ));
        }
        if use_inline {
            flat.insert("ca".into(), json!(self.get_all("ca")));
        } else if let Some(path) = self.get("cafile").filter(|s| !s.is_empty()) {
            let raw = match std::fs::read_to_string(path) {
                Ok(raw) => raw,
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(flat),
                Err(error) => return Err(error),
            };
            if !raw.is_empty() {
                const END: &str = "-----END CERTIFICATE-----";
                let certs = raw
                    .replace("\r\n", "\n")
                    .split(END)
                    .filter(|section| !section.trim().is_empty())
                    .map(|section| format!("{}{END}", section.trim_start()))
                    .collect::<Vec<_>>();
                flat.insert("ca".into(), json!(certs));
            }
        }
        Ok(flat)
    }

    /// Flatten a snapshot from defaults through CLI options. Relative release
    /// ages become Unix timestamps in milliseconds. Explicit dates remain
    /// strings. The result can include registry credentials and is not for display.
    pub fn flat_at(&self, now_millis: i64) -> Options {
        let mut flat = Options::new();
        let mut exact = false;
        let mut peer = false;
        for (source, mut layer) in self.display_layers() {
            // save-bundle reads an inherited save-peer, but enumerating
            // the layer must not replay save-peer and overwrite saveType.
            if let Some(value) = layer.get("save-peer") {
                peer = value == true;
            } else if let (true, Some(bundle)) = (peer, layer.get_mut("save-bundle")) {
                *bundle = Value::Bool(false);
            }
            // The save-prefix flattener reads save-exact from the same
            // object, including settings on its prototype chain.
            if let Some(value) = layer.get("save-exact") {
                exact = value.as_bool().unwrap_or(false);
            } else if exact && layer.contains_key("save-prefix") {
                layer.insert("save-exact".into(), Value::Bool(true));
            }
            let mut obj = layer.into_iter().collect();
            flatten_at(&mut obj, &mut flat, now_millis);
            if let Some(strategy) = self.install_strategy_alias(source) {
                flat.insert("installStrategy".into(), json!(strategy));
            }
        }
        // Individual layers above do not contain their prototype arrays.
        flat.insert("omit".into(), json!(self.omitted_dependencies()));
        flat
    }
}

// A single definition may be flattened with no supplied value. A layer
// omitting this key must still leave lower-priority layers unchanged.
fn flatten_progress(
    value: Option<&Value>,
    flat: &mut Options,
    stdout: bool,
    stderr: bool,
    terminal: bool,
) {
    let requested = value.is_some_and(|v| v == true);
    flat.insert(
        "progress".into(),
        json!(requested && stdout && stderr && terminal),
    );
}

fn flatten_with(
    obj: &mut Options,
    flat: &mut Options,
    stdout: bool,
    stderr: bool,
    terminal: bool,
    now: i64,
) {
    let mut omit = false;
    for key in obj.keys().cloned().collect::<Vec<_>>() {
        let key = key.as_str();
        let val = &obj[key];
        let enabled = val == true;
        let active = |k: &str| obj.get(k).is_some_and(|v| v == true);
        let (dest, value) = match key {
            s if s.starts_with("//") || s.starts_with('@') && s.ends_with(":registry") => {
                (s, val.clone())
            }
            "access" if val == "private" => ("access", json!("restricted")),
            "allow-scripts" => ("allowScripts", json!(comma_list(val))),
            "min-release-age" => {
                if obj.contains_key("before") || val.is_null() {
                    continue;
                }
                let Some(days) = val
                    .as_f64()
                    .or_else(|| crate::typed_field::number(val.as_str()?)?.as_f64())
                    .filter(|d| d.is_finite() && *d >= 0.0)
                else {
                    continue;
                };
                let cutoff = if days == 0.0 {
                    Value::Null
                } else {
                    // new Date(now - age) truncates the final timestamp,
                    // not the elapsed duration. A fractional millisecond
                    // can therefore change which release meets the cutoff.
                    json!((now as f64 - 86_400_000.0 * days) as i64)
                };
                ("before", cutoff)
            }
            "min-release-age-exclude" => {
                let entries = release_age_exclusions(list(val));
                ("minReleaseAgeExclude", json!(entries))
            }
            "also" | "dev" | "include" | "omit" | "only" | "optional" | "production" => {
                omit = true;
                continue;
            }
            "cache" => {
                let Some(dir) = val.as_str().map(Path::new) else {
                    continue;
                };
                // Standalone flatten() also accepts relative cache paths.
                // path.join normalizes them without resolving against cwd.
                let dir = crate::type_defs::normalize_path(dir);
                flat.insert("cache".into(), json!(dir.join("_cacache")));
                flat.insert("npxCache".into(), json!(dir.join("_npx")));
                ("tufCache", json!(dir.join("_tuf")))
            }
            "cache-max" if val.as_f64().is_some_and(|n| n <= 0.0) => ("preferOnline", json!(true)),
            "cache-min" if val.as_f64().is_some_and(|n| n >= 9999.0) => {
                ("preferOffline", json!(true))
            }
            "cache-max" | "cache-min" => continue,
            "color" => {
                flat.insert(
                    "logColor".into(),
                    json!(val == "always" || enabled && stderr),
                );
                ("color", json!(val == "always" || enabled && stdout))
            }
            "progress" => {
                flatten_progress(Some(val), flat, stdout, stderr, terminal);
                continue;
            }
            "description" | "searchopts" | "searchlimit" | "searchexclude" | "searchstaleness" => {
                search(flat, key, val);
                continue;
            }
            "fetch-retries"
            | "fetch-retry-factor"
            | "fetch-retry-maxtimeout"
            | "fetch-retry-mintimeout" => {
                let field = match key {
                    "fetch-retries" => "retries",
                    "fetch-retry-factor" => "factor",
                    "fetch-retry-maxtimeout" => "maxTimeout",
                    _ => "minTimeout",
                };
                let retry = flat.entry("retry").or_insert_with(|| json!({}));
                if !retry.is_object() {
                    *retry = json!({});
                }
                retry[field] = val.clone();
                continue;
            }
            "fetch-timeout" => ("timeout", val.clone()),
            "global" if enabled => {
                flat.insert("location".into(), json!("global"));
                ("global", json!(true))
            }
            "location" if val == "global" => {
                flat.insert("global".into(), json!(true));
                ("location", val.clone())
            }
            "location" if flat.get("global").is_some_and(|v| v == true) => {
                ("location", json!("global"))
            }
            "global-style" if enabled => ("installStrategy", json!("shallow")),
            "legacy-bundling" if enabled => ("installStrategy", json!("nested")),
            "global-style" | "legacy-bundling" => continue,
            "ignore-scripts" if enabled => {
                flat.insert("ignoreExtension".into(), json!(true));
                ("ignoreScripts", val.clone())
            }
            "lockfile-version" => (
                "lockfileVersion",
                val.as_str()
                    .and_then(|v| v.parse::<u32>().ok())
                    .map_or_else(|| val.clone(), |n| json!(n)),
            ),
            "loglevel" => ("silent", json!(val == "silent")),
            "maxsockets" => ("maxSockets", val.clone()),
            "noproxy" => ("noProxy", json!(list(val).join(","))),
            "otp" if !val.is_null() && val != "" => {
                flat.insert("otp".into(), val.clone());
                obj.insert("auth-type".into(), json!("legacy"));
                ("authType", json!("legacy"))
            }
            "package-lock" | "package-lock-only" => {
                if key == "package-lock-only" {
                    flat.insert("packageLockOnly".into(), val.clone());
                }
                if flat.get("packageLockOnly").is_some_and(|v| v == true) {
                    ("packageLock", json!(true))
                } else if key == "package-lock" {
                    ("packageLock", val.clone())
                } else {
                    continue;
                }
            }
            "save-bundle" => ("saveBundle", json!(enabled && !active("save-peer"))),
            "save-dev" | "save-peer" | "save-optional" | "save-prod" => {
                save_type(flat, &key[5..], enabled);
                continue;
            }
            "save-exact" | "save-prefix" => {
                let prefix = if active("save-exact") {
                    json!("")
                } else if let Some(v) = obj.get("save-prefix") {
                    v.clone()
                } else {
                    continue;
                };
                obj.insert("save-prefix".into(), prefix.clone());
                ("savePrefix", prefix)
            }
            "scope" => {
                let scope = match val.as_str() {
                    Some(s) if !s.is_empty() && !s.starts_with('@') => json!(format!("@{s}")),
                    _ => val.clone(),
                };
                flat.insert("projectScope".into(), scope.clone());
                ("scope", scope)
            }
            "strict-ssl" => ("strictSSL", val.clone()),
            // npm explicitly sets undefined on reset. The JSON-backed
            // options map uses a present null value to distinguish omission.
            "script-shell" if val.as_str().is_none_or(str::is_empty) => {
                ("scriptShell", Value::Null)
            }
            "tag" => ("defaultTag", val.clone()),
            "workspaces" => ("workspacesEnabled", json!(val != false)),
            "expect-results"
            | "expect-result-count"
            | "link"
            | "logs-dir"
            | "logs-max"
            | "long"
            | "node-options"
            | "allow-unused-patches"
            | "ignore-patch-failures"
            | "edit-dir"
            | "ignore-existing"
            | "keep-edit-dir"
            | "prefix"
            | "timing"
            | "to"
            | "update-notifier"
            | "usage"
            | "userconfig"
            | "version"
            | "versions"
            | "viewer"
            | "which"
            | "yes"
            | "workspace" => continue,
            s if s.starts_with("init-") && s != "init-private" || s.starts_with("init.") => {
                continue;
            }
            s if crate::valid_option(s) => {
                flat.insert(camel(s), val.clone());
                continue;
            }
            _ => continue,
        };
        flat.insert(dest.into(), value);
    }
    if omit {
        build_omit(obj, flat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // npm/cli 7acc3775 workspaces/config/test/definitions/definitions.js
    // "location", extended to an earlier layer setting global.
    #[test]
    fn location_observes_global_from_an_earlier_layer_until_disabled() {
        let mut flat = Options::new();
        let mut user = Options::from_iter([("global".into(), json!(true))]);
        let mut cli = Options::from_iter([("location".into(), json!("project"))]);
        flatten(&mut user, &mut flat);
        flatten(&mut cli, &mut flat);
        assert_eq!(flat["global"], true);
        assert_eq!(flat["location"], "global");
        assert_eq!(cli["location"], "project");

        let mut reset = Options::from_iter([("global".into(), json!(false))]);
        flatten(&mut reset, &mut flat);
        assert_eq!(flat["global"], false);
        assert_eq!(flat["location"], "global");
        flatten(&mut cli, &mut flat);
        assert_eq!(flat["location"], "project");
    }

    // npm/cli 7acc3775 workspaces/config/test/definitions/definitions.js
    // "save-bundle", extended to ConfigData's prototype chain.
    #[test]
    fn inherited_peer_disables_bundling_without_replaying_save_type() {
        use crate::{Config, Layer, Source};

        for (peer, bundle, kind) in [
            (None, false, "prod"),
            (Some("false"), true, "prod"),
            (Some("true"), false, "peer"),
        ] {
            let mut cfg = Config::default();
            let user = Layer::from([("save-peer".into(), vec!["true".into()])]);
            let project = Layer::from([("save-prod".into(), vec!["true".into()])]);
            let mut cli = Layer::from([("save-bundle".into(), vec!["true".into()])]);
            if let Some(flag) = peer {
                cli.insert("save-peer".into(), vec![flag.into()]);
            }
            cfg.insert_layer(Source::User, user).unwrap();
            cfg.insert_layer(Source::Project, project).unwrap();
            cfg.insert_layer(Source::Cli, cli).unwrap();
            let flat = cfg.flat_at(0);
            assert_eq!(flat["saveBundle"], bundle);
            assert_eq!(flat["saveType"], kind);
        }
    }

    // npm/cli 7acc3775 workspaces/config/lib/definitions/definitions.js
    // min-release-age-exclude uses String.trim on each pattern.
    #[test]
    fn release_age_exclusions_trim_before_deduplication_in_both_views() {
        use crate::{Config, Layer, Source};
        let values = vec![
            "@demo/pkg,\u{feff}alpha\u{feff}, \u{85}beta\u{85},".into(),
            "\u{feff},alpha, @demo/* ".into(),
        ];
        let mut cfg = Config::default();
        let layer = Layer::from([("min-release-age-exclude".into(), values)]);
        cfg.insert_layer(Source::User, layer).unwrap();
        let expected = ["@demo/pkg", "alpha", "\u{85}beta\u{85}", "@demo/*"];
        assert_eq!(cfg.min_release_age_exclude(), expected);
        assert_eq!(cfg.flat_at(0)["minReleaseAgeExclude"], json!(expected));
    }

    // npm/cli 7acc3775 config/lib/definitions/definitions.js searchopts
    // delegates to Node v24.0.0 lib/querystring.js parse (maxKeys 1000).
    #[test]
    fn empty_search_fields_count_toward_the_node_pair_limit() {
        for (empty, expected) in [
            (998, json!({"k":["first","last"]})),
            (999, json!({"k":"first"})),
            (1000, json!({})),
        ] {
            let query = format!("{}k=first&k=last&extra=unused", "&".repeat(empty));
            let mut flat = Options::new();
            search(&mut flat, "searchopts", &Value::String(query));
            assert_eq!(flat["search"]["opts"], expected);
            assert_eq!(flat["search"]["limit"], 20);
        }
    }

    // Node querystring.parse collects repeated decoded names in
    // encounter order, including an empty key and values without '='.
    #[test]
    fn repeated_search_fields_keep_decoded_values_in_order() {
        let query = "x=a+b&%78=b%26c&x&x=%2B&=unnamed&blank=";
        let mut flat = Options::new();
        search(&mut flat, "searchopts", &json!(query));
        let expected = json!({
            "x":["a b","b&c","","+"],
            "":"unnamed","blank":""
        });
        assert_eq!(flat["search"]["opts"], expected);
    }

    // npm/cli 7acc3775 workspaces/config/test/definitions/definitions.js
    // "search options", extending querystring.parse to decoded index keys.
    #[test]
    fn search_indices_precede_ordinary_keys_without_reordering_values() {
        let query = concat!(
            "letters=abc&10=first&%32=two&10=again&01=literal",
            "&+3=space&4294967295=last&0=zero",
        );
        let mut flat = Options::new();
        search(&mut flat, "searchopts", &json!(query));
        let opts = flat["search"]["opts"].as_object().unwrap();
        let keys: Vec<_> = opts.keys().map(String::as_str).collect();
        let expected = ["0", "2", "10", "letters", "01", " 3", "4294967295"];
        assert_eq!(keys, expected);
        assert_eq!(opts["10"], json!(["first", "again"]));
    }

    // npm/cli 7acc3775 workspaces/config/test/definitions/definitions.js
    // "search options", extended to a mixed-case exclusion string.
    #[test]
    fn search_exclusions_are_lowercase_only_in_the_flat_view() {
        let raw = "İSTANBUL Foo @Org/Pkg";
        let mut obj = Options::from_iter([("searchexclude".into(), json!(raw))]);
        let mut flat = Options::new();
        flatten(&mut obj, &mut flat);
        let expected = "i\u{307}stanbul foo @org/pkg";
        assert_eq!(flat["search"]["exclude"], expected);
        assert_eq!(flat["search"]["limit"], 20);
        assert_eq!(obj["searchexclude"], raw);
    }

    // npm/cli 7acc3775 workspaces/config/test/definitions/definitions.js
    // "cache-min" and "cache-max" use Number comparisons.
    #[test]
    fn cache_aliases_compare_fractions_and_include_the_exact_threshold() {
        for (key, option, boundary, delta) in [
            ("cache-min", "preferOffline", 9999.0, 0.25),
            ("cache-max", "preferOnline", 0.0, -0.25),
        ] {
            let values = [boundary - delta, boundary, boundary + delta];
            for (n, enabled) in values.into_iter().zip([false, true, true]) {
                let mut obj = Options::from_iter([(key.into(), json!(n))]);
                let mut flat = Options::new();
                flatten(&mut obj, &mut flat);
                assert_eq!(flat.get(option), enabled.then_some(&Value::Bool(true)));
            }
        }
    }

    // npm/cli 7acc3775 definitions.js min-release-age computes
    // new Date(Date.now() - 86400000 * age) before applying TimeClip.
    #[test]
    fn release_age_truncates_after_subtraction() {
        let now = 1_690_000_000_000;
        for (age, expected) in [
            (1e-8, 1_689_999_999_999_i64),
            (1.00000001, 1_689_913_599_999),
            (0.125000001, 1_689_989_199_999),
            (1e-12, now),
        ] {
            let mut obj = Options::from_iter([("min-release-age".into(), json!(age))]);
            let mut flat = Options::new();
            flatten_at(&mut obj, &mut flat, now);
            assert_eq!(flat["before"], expected);
        }
    }

    #[test]
    fn terminal_color() {
        for (color, out, err, expected, log) in [
            (json!("always"), false, false, true, true),
            (json!(false), true, true, false, false),
            (json!(true), false, false, false, false),
            (json!(true), true, false, true, false),
            (json!(true), false, true, false, true),
        ] {
            let mut flat = Options::new();
            flatten_with(
                &mut Options::from_iter([("color".into(), color)]),
                &mut flat,
                out,
                err,
                true,
                0,
            );
            assert_eq!(
                Value::Object(flat),
                json!({"color":expected,"logColor":log})
            );
        }
        for (value, expected) in [(None, true), (Some("0"), true), (Some("1"), false)] {
            let mut env = crate::Env::new();
            if let Some(value) = value {
                env.insert("NO_COLOR".into(), value.into());
            }
            let config = crate::Config {
                display_env: env,
                ..Default::default()
            };
            assert_eq!(
                config.display_layers()[&crate::Source::Default]["color"],
                expected
            );
        }
    }
    #[test]
    fn explicit_progress() {
        let mut flat = Options::new();
        flatten_progress(None, &mut flat, true, true, true);
        assert_eq!(
            flat,
            Options::from_iter([("progress".into(), json!(false))])
        );
        for (tty, terminal, expected) in [
            (true, true, true),
            (false, true, false),
            (true, false, false),
        ] {
            flatten_with(
                &mut Options::from_iter([("progress".into(), json!(true))]),
                &mut flat,
                tty,
                tty,
                terminal,
                0,
            );
            assert_eq!(
                flat,
                Options::from_iter([("progress".into(), json!(expected))])
            );
        }
    }

    #[test]
    fn script_shell() {
        let mut flat = Options::new();
        for (input, expected) in [
            (Value::Null, Value::Null),
            (json!("asdf"), json!("asdf")),
            (json!(""), Value::Null),
        ] {
            let mut options = Options::from_iter([("script-shell".into(), input)]);
            flatten(&mut options, &mut flat);
            assert_eq!(flat, Options::from_iter([("scriptShell".into(), expected)]));
        }
    }

    #[test]
    fn lifecycle_environment_keeps_the_earliest_effective_dev_omission() {
        use crate::{Config, Layer, Source};
        let mut cfg = Config::default();
        let omit = Layer::from([("omit".into(), vec!["dev".into()])]);
        let include = Layer::from([("include".into(), vec!["dev".into()])]);
        cfg.insert_layer(Source::Project, omit.clone()).unwrap();
        cfg.insert_layer(Source::Cli, include.clone()).unwrap();
        assert!(cfg.lifecycle_production());
        assert!(!cfg.dependency_omitted("dev"));

        let mut cfg = Config::default();
        cfg.insert_layer(Source::Project, include).unwrap();
        cfg.insert_layer(Source::Cli, omit).unwrap();
        assert!(!cfg.lifecycle_production());
        assert!(!cfg.dependency_omitted("dev"));
    }

    #[test]
    fn derived_includes_survive_higher_legacy_flags_until_replaced() {
        use crate::{Config, Layer, Source};
        for (key, value, override_key) in [
            ("production", "false", "only"),
            ("production", "false", "production"),
            ("also", "dev", "only"),
            ("dev", "true", "production"),
        ] {
            for replace in [false, true] {
                let mut cfg = Config::default();
                let project = Layer::from([(key.into(), vec![value.into()])]);
                let higher = if override_key == "only" {
                    "prod"
                } else {
                    "true"
                };
                let mut cli = Layer::from([(override_key.into(), vec![higher.into()])]);
                if key == "also" {
                    cli.insert("also".into(), vec!["null".into()]);
                } else if key == "dev" {
                    cli.insert("dev".into(), vec!["false".into()]);
                }
                if replace {
                    cli.insert("include".into(), vec!["optional".into()]);
                }
                cfg.insert_layer(Source::Project, project).unwrap();
                cfg.insert_layer(Source::Cli, cli).unwrap();
                assert_eq!(cfg.lifecycle_production(), replace, "{key} {override_key}");
                assert_eq!(cfg.dependency_omitted("dev"), replace);
                let expected = if replace { json!(["dev"]) } else { json!([]) };
                assert_eq!(cfg.flat_at(0)["omit"], expected);
            }
        }
    }

    #[test]
    fn inherited_optional_inclusion_is_replaced_only_by_a_new_include_list() {
        use crate::{Config, Layer, Source};
        for replace in [false, true] {
            let mut cfg = Config::default();
            let project = Layer::from([("optional".into(), vec!["true".into()])]);
            let mut cli = Layer::from([("optional".into(), vec!["false".into()])]);
            if replace {
                cli.insert("include".into(), vec!["peer".into()]);
            }
            cfg.insert_layer(Source::Project, project).unwrap();
            cfg.insert_layer(Source::Cli, cli).unwrap();
            assert_eq!(cfg.dependency_omitted("optional"), replace);
            assert!(!cfg.lifecycle_production());
            let expected = if replace {
                json!(["optional"])
            } else {
                json!([])
            };
            assert_eq!(cfg.flat_at(0)["omit"], expected);
        }
    }

    #[test]
    fn omission_plans_preserve_source_entries_and_lifecycle_decisions() {
        use crate::{Config, Layer, Source};
        for source in [Source::Environment, Source::User, Source::Project] {
            let mut cfg = Config::default();
            cfg.insert_layer(
                source,
                Layer::from([(
                    "omit".into(),
                    vec!["dev,optional".into(), "peer".into(), "peer".into()],
                )]),
            )
            .unwrap();
            assert_eq!(cfg.omitted_dependencies(), ["dev,optional", "peer"]);
            assert_eq!(cfg.flat_at(0)["omit"], json!(["dev,optional", "peer"]));
            assert!(!cfg.lifecycle_production());
            assert!(!cfg.dependency_omitted("optional"));
            cfg.insert_layer(
                Source::Cli,
                Layer::from([("omit".into(), vec!["dev,optional".into()])]),
            )
            .unwrap();
            assert_eq!(cfg.omitted_dependencies(), ["dev", "optional"]);
            assert!(cfg.lifecycle_production());

            let mut cfg = Config::default();
            cfg.insert_layer(
                source,
                Layer::from([
                    ("omit".into(), vec!["dev".into()]),
                    ("include".into(), vec!["dev,optional".into()]),
                ]),
            )
            .unwrap();
            assert_eq!(cfg.omitted_dependencies(), ["dev"]);
            assert!(cfg.lifecycle_production());
        }
    }

    #[test]
    fn omit_order_and_original_array_exports_are_independent() {
        use crate::{Config, Layer, Source};
        let mut cfg = Config::default();
        let project = Layer::from([("omit".into(), vec!["dev".into(), "optional".into()])]);
        let cli = Layer::from([
            ("omit".into(), vec!["peer".into(), "peer".into()]),
            ("include".into(), vec!["optional".into()]),
        ]);
        cfg.insert_layer(Source::Project, project).unwrap();
        cfg.insert_layer(Source::Cli, cli).unwrap();
        assert!(cfg.lifecycle_production());
        assert_eq!(cfg.omitted_dependencies(), ["peer"]);
        assert_eq!(cfg.flat_at(0)["omit"], json!(["peer"]));
        assert_eq!(cfg.get_all("omit"), ["peer", "peer"]);
    }

    #[test]
    fn delete_cli_override() {
        use crate::{Config, Layer, Source};
        let mut cfg = Config::default();
        for (source, tag) in [(Source::User, "fallback"), (Source::Cli, "temporary")] {
            cfg.insert_layer(source, Layer::from([("tag".to_string(), vec![tag.into()])]))
                .unwrap();
        }
        let before = cfg.flat_at(0);
        assert_eq!(before["defaultTag"], "temporary");
        cfg.layers.get_mut(&Source::Cli).unwrap().remove("tag");
        let after = cfg.flat_at(0);
        assert_eq!(after["defaultTag"], "fallback");
        assert_ne!(after, before);
    }
}
