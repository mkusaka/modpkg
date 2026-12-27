//! Port of npm-pick-manifest/lib/index.js. See LICENSE.md.
use chrono::{DateTime, NaiveDate};
use modpkg_node_semver::{Options as ParseOptions, Range, SemVer};
use modpkg_npm_package_arg::{Kind, resolve};
use serde_json::{Map, Value};
use std::{fmt, path::Path};

#[derive(Clone, Debug)]
pub struct Options {
    pub default_tag: String,
    /// Inclusive Unix millisecond timestamp.
    pub before: Option<i64>,
    /// The caller supplies the active Node version when checking engines.
    pub node_version: Option<String>,
    pub npm_version: Option<String>,
    pub include_staged: bool,
    pub avoid: Option<String>,
    pub avoid_strict: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            default_tag: "latest".into(),
            before: None,
            node_version: None,
            npm_version: None,
            include_staged: false,
            avoid: None,
            avoid_strict: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
    pub wanted: String,
    pub versions: Vec<String>,
    pub avoid: Option<String>,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Error {}

pub fn timestamp(date: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(date)
        .map(|v| v.timestamp_millis())
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(date, "%Y-%m-%d")
                .ok()?
                .and_hms_opt(0, 0, 0)
                .map(|v| v.and_utc().timestamp_millis())
        })
}

fn engine_ok(manifest: &Value, o: &Options) -> bool {
    modpkg_npm_install_checks::check_engine(
        manifest,
        o.npm_version.as_deref(),
        o.node_version.as_deref(),
        false,
    )
    .is_ok()
}
fn deprecated(m: &Value) -> bool {
    match &m["deprecated"] {
        Value::String(s) => !s.is_empty(),
        Value::Bool(b) => *b,
        _ => false,
    }
}
fn normalize_bin(m: &mut Value) {
    let Some(obj) = m.as_object_mut() else { return };
    let mut clean = Map::new();
    let mut add = |key: &str, path: &str| {
        let base = key
            .trim_end_matches(['/', '\\', ':'])
            .rsplit(['/', '\\', ':'])
            .next()
            .unwrap_or("");
        if matches!(base, "" | "." | "..") {
            return;
        }
        let mut parts = vec![];
        for part in path.split(['/', '\\']) {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                p => parts.push(p),
            }
        }
        if !parts.is_empty() {
            clean.insert(base.into(), parts.join("/").into());
        }
    };
    match obj.remove("bin") {
        Some(Value::String(path)) => {
            if let Some(name) = obj.get("name").and_then(Value::as_str) {
                add(name, &path)
            }
        }
        Some(Value::Array(paths)) => {
            for path in paths.iter().filter_map(Value::as_str) {
                add(path, path)
            }
        }
        Some(Value::Object(bins)) => {
            for (k, v) in bins {
                if let Some(path) = v.as_str() {
                    add(&k, path)
                }
            }
        }
        _ => {}
    }
    if !clean.is_empty() {
        obj.insert("bin".into(), Value::Object(clean));
    }
}

const LOOSE: ParseOptions = ParseOptions {
    loose: true,
    include_prerelease: false,
};
fn pick(pack: &Value, wanted: &str, o: &Options) -> Result<(String, Value), Error> {
    let name = pack["name"].as_str();
    let label = name.unwrap_or("undefined");
    let empty = Map::new();
    let versions = pack["versions"].as_object().unwrap_or(&empty);
    let restricted = pack["policyRestrictions"]["versions"]
        .as_object()
        .unwrap_or(&empty);
    let staged = if o.include_staged {
        pack["stagedVersions"]["versions"]
            .as_object()
            .unwrap_or(&empty)
    } else {
        &empty
    };
    let error = |code, message| Error {
        code,
        message,
        wanted: wanted.into(),
        versions: versions.keys().cloned().collect(),
        avoid: o.avoid.clone(),
    };
    let spec = resolve(
        name,
        if wanted.is_empty() {
            &o.default_tag
        } else {
            wanted
        },
        Path::new("."),
    )
    .map_err(|e| error(e.code, e.message))?;
    let before = |v: &str| match (pack["time"][v].as_str(), o.before) {
        (Some(date), Some(limit)) => timestamp(date).is_some_and(|ms| ms <= limit),
        _ => true,
    };
    let avoid = o.avoid.as_deref().filter(|s| !s.is_empty()).and_then(|s| {
        Range::parse_with(
            s,
            ParseOptions {
                include_prerelease: true,
                ..LOOSE
            },
        )
        .ok()
    });
    let avoided = |v: &str| {
        avoid
            .as_ref()
            .is_some_and(|r| SemVer::parse_with(v, LOOSE).is_ok_and(|v| r.test(&v)))
    };
    let tags = &pack["dist-tags"];
    let mut request = wanted.to_string();
    let mut exact = None;
    match spec.kind {
        Kind::Tag if !wanted.is_empty() => {
            if let Some(v) = tags[wanted].as_str() {
                if before(v) {
                    exact = Some(v.to_owned());
                } else {
                    request = format!("<={v}");
                }
            } else {
                exact = Some(String::new());
            }
        }
        Kind::Version if !wanted.is_empty() => {
            exact = Some(
                SemVer::parse_with(wanted, LOOSE)
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
            )
        }
        Kind::Tag | Kind::Version => request = "*".into(),
        Kind::Range => {}
        _ => {
            return Err(error(
                "EINVALIDSPEC",
                "Only tag, version, and range are supported".into(),
            ));
        }
    }
    let selected = if let Some(v) = exact {
        versions
            .get(&v)
            .or_else(|| staged.get(&v))
            .or_else(|| restricted.get(&v))
            .filter(|_| before(&v))
            .map(|entry| (v, entry))
    } else {
        let range = Range::parse_with(&request, LOOSE).ok();
        let matches = |v: &str| {
            range
                .as_ref()
                .is_some_and(|r| SemVer::parse_with(v, LOOSE).is_ok_and(|v| r.test(&v)))
        };
        if let Some(v) = tags[&o.default_tag].as_str()
            && (request == "*" || matches(v))
            && !restricted.contains_key(v)
            && !avoided(v)
            && let Some(m) = versions.get(v)
            && before(v)
            && engine_ok(m, o)
            && !deprecated(m)
            && !staged.contains_key(v)
        {
            return Ok((v.to_string(), m.clone()));
        }
        let mut entries: Vec<_> = versions
            .iter()
            .chain(staged)
            .chain(restricted)
            .filter(|(v, _)| before(v))
            .collect();
        if entries.is_empty() {
            return Err(error(
                "ENOVERSIONS",
                format!("No versions available for {label}"),
            ));
        }
        entries.retain(|(v, _)| matches(v));
        entries.sort_by_cached_key(|(v, m)| {
            let engine = engine_ok(m, o);
            let fresh = !deprecated(m);
            std::cmp::Reverse((
                !avoided(v),
                !restricted.contains_key(*v),
                !staged.contains_key(*v),
                fresh && engine,
                engine,
                fresh,
                SemVer::parse_with(v, LOOSE).ok(),
            ))
        });
        entries.into_iter().next().map(|(v, m)| (v.clone(), m))
    };
    let suffix = o
        .before
        .map(|t| format!(" with a date before {t}"))
        .unwrap_or_default();
    let (listing, manifest) = selected.ok_or_else(|| {
        error(
            "ETARGET",
            format!("No matching version found for {label}@{wanted}{suffix}."),
        )
    })?;
    let mut result = manifest.clone();
    if let Some(v) = result["version"].as_str()
        && avoided(v)
    {
        if !o.avoid_strict {
            result["_shouldAvoid"] = true.into();
        } else {
            let loose = Options {
                avoid_strict: false,
                ..o.clone()
            };
            for (major, target) in [(false, format!("^{v}")), (true, "*".into())] {
                let (key, mut next) = pick(pack, &target, &loose)?;
                if next["_shouldAvoid"] != true {
                    next["_outsideDependencyRange"] = true.into();
                    next["_isSemVerMajor"] = major.into();
                    return Ok((key, next));
                }
            }
            return Err(error(
                "ETARGET",
                format!("No avoidable versions for {label}"),
            ));
        }
    }
    Ok((listing, result))
}
pub fn pick_manifest(packument: &Value, wanted: &str, options: &Options) -> Result<Value, Error> {
    pick_manifest_with_key(packument, wanted, options).map(|(_, value)| value)
}

/// Retain the exact version-map key separately from the manifest's own version.
/// A package's declared identity must not determine which listing was chosen.
pub fn pick_manifest_with_key(
    packument: &Value,
    wanted: &str,
    options: &Options,
) -> Result<(String, Value), Error> {
    let (key, mut picked) = pick(packument, wanted, options)?;
    normalize_bin(&mut picked);
    let policy = &packument["policyRestrictions"];
    if let Some(version) = picked["version"].as_str()
        && !policy["versions"][version].is_null()
    {
        let name = packument["name"].as_str().unwrap_or("undefined");
        let message = policy["message"].as_str().unwrap_or("");
        return Err(Error {
            code: "E403",
            message: format!(
                "Could not download {name}@{wanted} due to policy violations:\n{message}"
            ),
            wanted: wanted.into(),
            versions: packument["versions"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.keys().cloned())
                .collect(),
            avoid: options.avoid.clone(),
        });
    }
    Ok((key, picked))
}
