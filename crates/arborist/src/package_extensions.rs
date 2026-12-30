//! Root-owned declarative repairs from @npmcli/arborist/lib/package-extensions.js.
use crate::{node::declaration_entries, Error};
use modpkg_node_semver::{Options, Range, SemVer};
use serde_json::{json, Value};

const FIELDS: [&str; 4] = [
    "dependencies",
    "optionalDependencies",
    "peerDependencies",
    "peerDependenciesMeta",
];
const OPTIONS: Options = Options {
    loose: true,
    include_prerelease: false,
};

pub fn parse_selector(key: &str) -> Result<(&str, Option<&str>), Error> {
    let (name, range) = crate::patched_dependencies::parse_selector(key);
    let invalid = |message: String| Error::new("EEXTENSIONSELECTOR", message);
    if key.is_empty() {
        let message = "Invalid packageExtensions selector: \"\"";
        return Err(invalid(message.to_owned()));
    }
    if !modpkg_validate_npm_package_name::validate(name).valid_for_old_packages {
        return Err(invalid(format!(
            "Invalid package name in packageExtensions selector: \"{key}\""
        )));
    }
    if let Some(spec) = range {
        let blank = |c: char| c.is_whitespace() || c == '\u{feff}';
        if spec.trim_matches(blank).is_empty() {
            return Err(invalid(format!(
                "Invalid packageExtensions selector: \"{key}\". \
                 Use the name only to match every version."
            )));
        }
        if Range::parse_with(spec, OPTIONS).is_err() {
            return Err(invalid(format!(
                "Invalid version range in packageExtensions selector: \"{key}\". \
                 Selectors accept a package name with an optional semver range only."
            )));
        }
    }
    Ok((name, range))
}

pub fn range_matches(range: Option<&str>, version: &str) -> bool {
    range.is_none_or(|spec| {
        Range::parse_with(spec, OPTIONS).is_ok_and(|range| matches_version(&range, version))
    })
}
fn matches_version(range: &Range, version: &str) -> bool {
    SemVer::parse_with(version, OPTIONS).is_ok_and(|version| range.test(&version))
}

// Append into one buffer so nested peer metadata does not allocate and
// rejoin a separate string for each array item and object property.
fn write_canonical(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i != 0 {
                    out.push(b',');
                }
                write_canonical(item, out);
            }
            out.push(b']');
        }
        Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
            out.push(b'{');
            for (i, (key, item)) in entries.into_iter().enumerate() {
                if i != 0 {
                    out.push(b',');
                }
                serde_json::to_writer(&mut *out, key).expect("JSON key");
                out.push(b':');
                write_canonical(item, out);
            }
            out.push(b'}');
        }
        Value::Number(n) => {
            // JSON.parse converts even integer tokens to a JS Number before
            // JSON.stringify applies its decimal and exponent thresholds.
            let mut buffer = ryu_js::Buffer::new();
            if let Some(number) = n.as_f64().filter(|n| n.is_finite()) {
                out.extend_from_slice(buffer.format_finite(number).as_bytes());
            } else {
                out.extend_from_slice(b"null");
            }
        }
        _ => serde_json::to_writer(out, value).expect("JSON primitive"),
    }
}

pub fn canonical_stringify(value: &Value) -> String {
    let mut bytes = Vec::new();
    write_canonical(value, &mut bytes);
    String::from_utf8(bytes).expect("UTF-8 JSON")
}

pub fn canonical_hash(value: &Value) -> Result<String, Error> {
    let mut bytes = Vec::new();
    write_canonical(value, &mut bytes);
    modpkg_ssri::from_data(&bytes, "sha512")
        .map(|hash| hash.to_string())
        .map_err(|e| Error::new("EEXTENSIONVALUE", e.to_string()))
}

fn validate(key: &str, extension: &Value) -> Result<(), Error> {
    let invalid = |suffix: &str| {
        Error::new(
            "EEXTENSIONVALUE",
            format!("packageExtensions[\"{key}\"]{suffix} must be an object"),
        )
    };
    // Check all field shapes before inspecting entries. npm reports these
    // errors in declaration order, then checks deletions in field order.
    let fields = extension.as_object().ok_or_else(|| invalid(""))?;
    for (field, value) in declaration_entries(fields) {
        if !FIELDS.contains(&field.as_str()) {
            return Err(Error::new(
                "EEXTENSIONFIELD",
                format!(
                    "packageExtensions[\"{key}\"] has unsupported field \"{field}\". \
                     Supported fields: {}.",
                    FIELDS.join(", ")
                ),
            ));
        }
        if !value.is_object() {
            return Err(invalid(&format!(".{field}")));
        }
    }
    for field in FIELDS {
        let Some(entries) = extension[field].as_object() else {
            continue;
        };
        for (name, entry) in declaration_entries(entries) {
            if field == "peerDependenciesMeta" {
                if !entry.is_object() {
                    return Err(invalid(&format!(".{field}.{name}")));
                }
            } else if entry.is_null() || entry == false || entry == "-" {
                return Err(Error::new(
                    "EEXTENSIONDELETE",
                    format!(
                        "packageExtensions[\"{key}\"].{field}.{name} attempts deletion, \
                         which is not supported."
                    ),
                ));
            }
        }
    }
    Ok(())
}

#[derive(Debug)]
pub struct Selector {
    pub key: String,
    name: String,
    range: Option<Range>,
    extension: Value,
}

#[derive(Debug, Default)]
pub struct PackageExtensions {
    selectors: Vec<Selector>,
    pub hash: Option<String>,
}

#[derive(Debug)]
pub struct Applied {
    pub pkg: Value,
    pub applied: Value,
}

impl PackageExtensions {
    pub fn new(raw: Option<&Value>) -> Result<Self, Error> {
        let Some(raw) = raw else {
            return Ok(Self::default());
        };
        let rules = raw
            .as_object()
            .ok_or_else(|| Error::new("EEXTENSIONROOT", "packageExtensions must be an object"))?;
        let mut selectors = Vec::with_capacity(rules.len());
        for (key, extension) in declaration_entries(rules) {
            let (name, range) = parse_selector(key)?;
            validate(key, extension)?;
            selectors.push(Selector {
                key: key.clone(),
                name: name.into(),
                range: range.map(|s| Range::parse_with(s, OPTIONS).expect("validated selector")),
                extension: extension.clone(),
            });
        }
        Ok(Self {
            selectors,
            hash: Some(canonical_hash(raw)?),
        })
    }

    fn matching<'a>(
        &'a self,
        name: &'a str,
        version: &'a str,
    ) -> impl Iterator<Item = &'a Selector> {
        self.selectors.iter().filter(move |s| {
            s.name == name && s.range.as_ref().is_none_or(|r| matches_version(r, version))
        })
    }
    pub fn would_match(&self, name: &str, version: &str) -> bool {
        self.matching(name, version).next().is_some()
    }
    pub fn selector<'a>(
        &'a self,
        name: &'a str,
        version: &'a str,
    ) -> Result<Option<&'a Selector>, Error> {
        let mut matches = self.matching(name, version);
        let first = matches.next();
        if let Some(second) = matches.next() {
            let keys = first
                .into_iter()
                .chain(std::iter::once(second))
                .chain(matches)
                .map(|selector| format!("\"{}\"", selector.key))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(Error::new(
                "EEXTENSIONCONFLICT",
                format!(
                    "Multiple packageExtensions selectors match {name}@{version}: {keys}. \
                     Narrow or remove one of the overlapping rules."
                ),
            ));
        }
        Ok(first)
    }
    pub fn apply(&self, pkg: &Value) -> Result<Option<Applied>, Error> {
        let Some(name) = pkg["name"].as_str() else {
            return Ok(None);
        };
        let Some(selector) = self.selector(name, pkg["version"].as_str().unwrap_or(""))? else {
            return Ok(None);
        };
        let mut next = pkg.clone();
        let mut applied = json!({"selector":selector.key});
        for field in FIELDS {
            let Some(entries) = selector.extension[field].as_object() else {
                continue;
            };
            // Normal dependency maps are created on the first addition;
            // peer maps are initialized even for an empty extension.
            if entries.is_empty() && !field.starts_with("peer") {
                continue;
            }
            if !crate::node::truthy(&next[field]) {
                next[field] = json!({});
            } else if !next[field].is_object() {
                return Err(Error::new(
                    "EEXTENSIONVALUE",
                    format!("Invalid {field} on {name}"),
                ));
            }
            let mut changed = Vec::with_capacity(entries.len());
            for (dep, val) in declaration_entries(entries) {
                if FIELDS[..2].contains(&field) {
                    for &old in &FIELDS[..2] {
                        if next[old].get(dep).is_some() {
                            let key = &selector.key;
                            return Err(Error::new(
                                "EEXTENSIONDUPDEP",
                                format!(
                                    "packageExtensions[\"{key}\"].{field}.{dep} conflicts with \
                                     the package's existing {old}.{dep}. Use overrides to change \
                                     a dependency version; packageExtensions only adds missing \
                                     dependencies."
                                ),
                            ));
                        }
                    }
                }
                if field == "peerDependenciesMeta" {
                    if next["peerDependencies"].get(dep).is_none() {
                        let key = &selector.key;
                        return Err(Error::new(
                            "EEXTENSIONORPHANMETA",
                            format!(
                                "packageExtensions[\"{key}\"].peerDependenciesMeta.{dep} has no \
                                 corresponding peerDependencies.{dep} after extension application."
                            ),
                        ));
                    }
                    let mut merged = next[field][dep].as_object().cloned().unwrap_or_default();
                    merged.extend(val.as_object().unwrap().clone());
                    next[field][dep] = Value::Object(merged);
                } else {
                    next[field][dep] = val.clone();
                }
                changed.push(Value::String(dep.clone()));
            }
            if !changed.is_empty() {
                applied[field] = Value::Array(changed);
            }
        }
        Ok(Some(Applied { pkg: next, applied }))
    }
}

impl PackageExtensions {
    /// Third-party manifests cannot declare root policy or invent provenance.
    pub(crate) fn candidate(&self, mut pkg: Value) -> Result<Value, Error> {
        if let Some(map) = pkg.as_object_mut() {
            for key in [
                "packageExtensions",
                "packageExtensionsHash",
                "packageExtensionsApplied",
            ] {
                map.shift_remove(key);
            }
        }
        if let Some(applied) = self.apply(&pkg)? {
            pkg = applied.pkg;
            pkg["packageExtensionsApplied"] = applied.applied;
        }
        Ok(pkg)
    }

    /// Installed manifests may already contain the repair recorded in the
    /// hidden lock. Reconstruct the original input only for identical edges,
    /// then require the current root policy to reproduce the same provenance.
    pub(crate) fn installed(
        &self,
        pkg: Value,
        recorded: impl FnOnce() -> Option<Value>,
    ) -> Result<Value, Error> {
        let name = pkg["name"].as_str().unwrap_or_default();
        let version = pkg["version"].as_str().unwrap_or_default();
        let Some(rule) = self.selector(name, version)? else {
            return self.candidate(pkg);
        };
        let duplicates = FIELDS[..2].iter().any(|&field| {
            rule.extension[field]
                .as_object()
                .is_some_and(|deps| deps.keys().any(|key| pkg[field].get(key).is_some()))
        });
        if !duplicates {
            return self.candidate(pkg);
        }
        let Some(meta) = recorded() else {
            return self.candidate(pkg);
        };
        let applied = &meta["packageExtensionsApplied"];
        if meta["version"] != version
            || meta.get("name").is_some_and(|n| n != name)
            || applied["selector"] != rule.key
        {
            return self.candidate(pkg);
        }
        let mut replay = pkg.clone();
        for field in &FIELDS[..2] {
            if let Some(deps) = rule.extension[*field].as_object() {
                for (dep, spec) in deps {
                    if pkg[*field].get(dep) == Some(spec) && meta[*field].get(dep) == Some(spec) {
                        if let Some(map) = replay[*field].as_object_mut() {
                            map.shift_remove(dep);
                        }
                    }
                }
            }
        }
        let repaired = self.candidate(replay)?;
        if repaired["packageExtensionsApplied"] != *applied {
            return self.candidate(pkg);
        }
        Ok(repaired)
    }

    pub(crate) fn validate_frozen(&self, lock: &crate::Shrinkwrap) -> Result<(), Error> {
        let recorded = lock
            .packages
            .get("")
            .and_then(|root| root["packageExtensionsHash"].as_str());
        if recorded != self.hash.as_deref() {
            return Err(Error::new(
                "EUSAGE",
                "Lockfile out of sync: packageExtensions",
            ));
        }
        if recorded.is_none() {
            return Ok(());
        }
        for (location, pkg) in &lock.packages {
            if pkg["link"] == true || !location.split('/').any(|p| p == "node_modules") {
                continue;
            }
            let name = pkg["name"]
                .as_str()
                .unwrap_or_else(|| location.rsplit("node_modules/").next().unwrap_or(""));
            let version = pkg["version"].as_str().unwrap_or_default();
            let selected = self.selector(name, version)?;
            let applied = pkg.get("packageExtensionsApplied");
            if selected.map(|s| s.key.as_str()) != applied.and_then(|a| a["selector"].as_str()) {
                return Err(Error::new(
                    "EUSAGE",
                    format!("Stale packageExtensions provenance for {location}"),
                ));
            }
            if let Some(rule) = selected {
                for field in FIELDS {
                    let Some(entries) = rule.extension[field].as_object() else {
                        continue;
                    };
                    for (dep, expected) in declaration_entries(entries) {
                        let actual = &pkg[field][dep];
                        let matches = if field == "peerDependenciesMeta" {
                            expected
                                .as_object()
                                .unwrap()
                                .iter()
                                .all(|(k, v)| actual.get(k) == Some(v))
                        } else {
                            actual == expected
                        };
                        if !matches {
                            return Err(Error::new("EUSAGE",format!("Stale packageExtensions declaration for {location}: {field}.{dep}")));
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

impl crate::Node {
    /// Attach provenance to an individual repaired edge without exposing
    /// unrelated entries in the same manifest.
    pub fn explain_edge(
        &self,
        edge: &crate::Edge,
        from: Option<Value>,
        error: Option<&str>,
    ) -> Value {
        let mut result = edge.explain(from, self.bundles(&edge.name), error);
        let transform = &self.package["npmExtensionApplied"];
        if transform["extensionPoint"] == crate::npm_extension::EXTENSION_POINT {
            if let Some(field) = FIELDS.iter().find(|field| {
                transform[**field]
                    .as_array()
                    .is_some_and(|names| names.iter().any(|name| name == &edge.name))
            }) {
                result["npmExtension"] = json!({
                    "extensionPoint":crate::npm_extension::EXTENSION_POINT,"field":field
                });
            }
        }
        let applied = &self.package["packageExtensionsApplied"];
        if let Some(selector) = applied["selector"].as_str() {
            if let Some(field) = FIELDS.iter().find(|field| {
                applied[**field]
                    .as_array()
                    .is_some_and(|names| names.iter().any(|name| name == &edge.name))
            }) {
                result["packageExtensions"] = json!({"selector":selector,"field":field});
            }
        }
        result
    }
}

impl crate::Tree {
    /// npm considers each workspace target once, independently of the
    /// number of links to it. A workspace's own rules never affect siblings.
    pub fn workspace_extension_warnings(&self, root: &std::path::Path) -> Vec<String> {
        let Some(project) = self
            .root()
            .filter(|p| p.package["workspaces"].is_array() || p.package["workspaces"].is_object())
        else {
            return Vec::new();
        };
        let rules =
            PackageExtensions::new(project.package.get("packageExtensions")).unwrap_or_default();
        let mut warnings = Vec::new();
        let mut files = Vec::new();
        for (location, node) in self.inventory.iter() {
            if node.target.is_some() || !self.is_workspace(node) {
                continue;
            }
            // Both warning passes inspect the target's folder name, not
            // the workspace alias used for the node_modules link.
            let name = &node.name;
            let version = node.version();
            if rules.hash.is_some() {
                if node.package.get("packageExtensions").is_some() {
                    warnings.push(format!(
                        "packageExtensions \"packageExtensions\" in workspace {name} is ignored; \
                         it is only honored at the workspace root"
                    ));
                }
                if rules.would_match(name, version) {
                    warnings.push(format!(
                        "packageExtensions selector matches workspace package {name}@{version}; \
                         edit its package.json directly instead of using packageExtensions"
                    ));
                }
            }
            let relative = std::path::Path::new(location);
            if relative
                .components()
                .all(|p| matches!(p, std::path::Component::Normal(_)))
                && [".npm-extension.mjs", ".npm-extension.cjs"]
                    .iter()
                    .any(|file| root.join(relative).join(file).exists())
            {
                files.push(format!(
                    "npm-extension \".npm-extension\" in workspace {name} is ignored; \
                     it is only honored at the workspace root"
                ));
            }
        }
        warnings.extend(files);
        warnings
    }
}

#[cfg(test)]
mod installed_tests {
    use super::*;

    #[test]
    fn replay_requires_matching_root_and_lock() {
        let rules = json!({"foo@1":{"dependencies":{"bar":"^1.0.0"}}});
        let extensions = PackageExtensions::new(Some(&rules)).unwrap();
        let pkg = json!({"name":"foo","version":"1.0.0","dependencies":{"bar":"^1.0.0"}});
        let meta = json!({
            "version":"1.0.0","dependencies":{"bar":"^1.0.0"},
            "packageExtensionsApplied":{"selector":"foo@1","dependencies":["bar"]}
        });
        let result = extensions
            .installed(pkg.clone(), || Some(meta.clone()))
            .unwrap();
        assert_eq!(result["dependencies"], pkg["dependencies"]);
        assert_eq!(
            result["packageExtensionsApplied"],
            meta["packageExtensionsApplied"]
        );
        for pointer in [
            "/version",
            "/dependencies/bar",
            "/packageExtensionsApplied/selector",
            "/packageExtensionsApplied/dependencies/0",
        ] {
            let mut stale = meta.clone();
            *stale.pointer_mut(pointer).unwrap() = json!("2.0.0");
            let error = extensions
                .installed(pkg.clone(), || Some(stale))
                .unwrap_err();
            assert_eq!(error.code, "EEXTENSIONDUPDEP");
        }
        let mut forged = pkg;
        forged["packageExtensionsApplied"] = meta["packageExtensionsApplied"].clone();
        let error = extensions.installed(forged, || None).unwrap_err();
        assert_eq!(error.code, "EEXTENSIONDUPDEP");
    }
}
