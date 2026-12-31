//! v1 loadAll/fixDependencies and v2 buildLegacyLockfile from lib/shrinkwrap.js.
use super::{BundleInference, PackageTable, MAX_LOCKFILE_VERSION};
use crate::arborist::local::{archive_request, is_tarball};
use crate::{can_place_dep::child_location, Error, Tree};
use modpkg_npm_package_arg::{resolve, Kind};
use serde_json::{json, Map, Value};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

// lib/version-from-tgz.js. Registry-style URLs identify the package
// independently of the installation slot. Other URLs need a matching base.
fn archive_version<'a>(slot: &str, source: &'a str) -> Option<(String, &'a str)> {
    let (name, version) = archive_version_parts(slot, source)?;
    // version-from-tgz.js returns parsed.version. Both paths validate
    // the entire version before removing the prefix and build metadata.
    let version = version.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    let version = version.strip_prefix('v').unwrap_or(version);
    let version = version.split_once('+').map_or(version, |(core, _)| core);
    Some((name, version))
}

fn archive_version_parts<'a>(slot: &str, source: &'a str) -> Option<(String, &'a str)> {
    if !source.starts_with("file:")
        && source
            .rsplit_once("/-/")
            .is_some_and(|(_, file)| !file.contains('/'))
    {
        return crate::script_allowed::version_from_tgz(source);
    }
    let base = source
        .strip_prefix("file:")
        .unwrap_or(source)
        .rsplit('/')
        .next()?
        .strip_suffix(".tgz")?;
    let name = slot.rsplit('/').next()?;
    let version = base.strip_prefix(name)?.strip_prefix('-')?;
    modpkg_node_semver::SemVer::parse(version).ok()?;
    Some((slot.to_owned(), version))
}

// Shrinkwrap.load compares the original header numerically. Accept
// decimal spellings of supported integers in this read-only copy.
// A falsy header selects a default version but predates the v2 format.
fn inspection_header(raw: &Value) -> Result<Option<u64>, Error> {
    if !crate::node::truthy(raw) {
        return Ok(None);
    }
    let number = raw.as_f64().or_else(|| {
        raw.as_str()?
            .trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{85}')
            .parse::<f64>()
            .ok()
    });
    if let Some(version) = number {
        if version > MAX_LOCKFILE_VERSION as f64 {
            let text = raw.as_str().map_or_else(|| version.to_string(), String::from);
            return Err(Error::new(
                "ELOCKFILEVERSION",
                format!("Unsupported lockfileVersion {text}. This npm only supports up to {MAX_LOCKFILE_VERSION}. Please upgrade npm."),
            ));
        }
        if version >= 1.0 && version.fract() == 0.0 {
            return Ok(Some(version as u64));
        }
    }
    Err(Error::new("ELOCKFILEVERSION", "Invalid lockfileVersion"))
}

impl super::Shrinkwrap {
    // Keep the strict disk parser for load_virtual(), including malformed
    // JSON diagnostics. Only a migrated root lacks the dev declaration.
    pub(crate) fn load_virtual_metadata(root: &Path) -> Result<Self, Error> {
        let mut document = Self::read_document(root)?;
        let legacy = document["packages"].is_null() && document["dependencies"].is_object();
        let headerless = document["packages"].is_object() && document["lockfileVersion"].is_null();
        if headerless {
            document["lockfileVersion"] = json!(3);
        }
        let mut lock = Self::take_packages(&mut document)?;
        if headerless {
            lock.bundle_inference = BundleInference::All;
        }
        let requires = crate::node::truthy(&document["requires"]);
        lock.ancient = (headerless || lock.version < 2) && !requires;
        if legacy {
            lock.hydrate_legacy_root(root, true)?;
            lock.project_legacy_root(&document);
        }
        Ok(lock)
    }

    /// Read-only ls/query projection of the legacy table. Installation and
    /// lockfile writers keep the exact pins and validation from load().
    pub fn load_for_inspection(root: &Path) -> Result<Self, Error> {
        // A parse failure leaves Shrinkwrap.loadedFromDisk false. loadVirtual
        // reports ENOLOCK, whereas install must retain the parse error.
        let mut document = Self::read_document(root).map_err(|error| {
            if error.code == "EJSONPARSE" {
                Self::missing_document()
            } else {
                error
            }
        })?;
        // Shrinkwrap.#loadAll detects legacy data from the tables, even
        // under newer headers. Decide before take_packages moves the map.
        let missing_packages = !crate::node::truthy(&document["packages"]);
        let legacy = missing_packages
            && (document["dependencies"].is_object() || document["dependencies"].is_array());
        let header = inspection_header(&document["lockfileVersion"])?;
        if legacy {
            if header.is_some_and(|v| v >= 2)
                && (root.join("package-lock.json").is_symlink()
                    || root.join("package.json").is_symlink())
            {
                return Err(Error::new("EINVALIDLOCATION", "symlinked project metadata"));
            }
            // Only adapt the read-only copy, before the strict v1 reader.
            document["lockfileVersion"] = json!(1);
            document["packages"] = Value::Null;
            normalize_inspected_legacy(root, &mut document);
        } else if document.is_object() {
            // A readable empty document still builds a virtual root. The
            // manifest's missing edges are surfaced in ls and query as usual.
            if missing_packages || document["packages"].as_array().is_some_and(Vec::is_empty) {
                document["packages"] = json!({});
            }
            document["lockfileVersion"] = json!(header.unwrap_or(3));
        }
        let mut lock = Self::take_packages(&mut document)?;
        // Shrinkwrap.load checks the original header before migration.
        // A synthetic v1 header must not suppress flag recalculation.
        if header.is_some_and(|v| v >= 2) {
            lock.bundle_inference = BundleInference::None;
        } else if !legacy && !missing_packages {
            lock.bundle_inference = BundleInference::All;
        }
        let requires = crate::node::truthy(&document["requires"]);
        lock.ancient = header.is_none_or(|v| v < 2) && !requires;
        if legacy {
            let mut pending = vec![(String::new(), &document)];
            let mut targets = HashMap::new();
            while let Some((parent, entry)) = pending.pop() {
                let Some(deps) = entry["dependencies"].as_object() else {
                    continue;
                };
                let start = pending.len();
                for (name, dep) in crate::node::declaration_entries(deps) {
                    let location = child_location(&parent, name);
                    let Some(meta) = lock.packages.get_mut(&location) else {
                        continue;
                    };
                    if meta["link"] == true {
                        // #loadAll projects child records below the
                        // directory target. Never descend through a
                        // synthetic link to an installed package slot.
                        if let Some(target) = meta["resolved"].as_str().filter(|loc| {
                            !loc.is_empty() && !loc.split('/').any(|part| part == "node_modules")
                        }) {
                            targets.entry(target.to_owned()).or_insert((name, dep));
                            pending.push((target.to_owned(), dep));
                        }
                        continue;
                    }
                    // loadVirtual runs #assignBundles only for an original
                    // pre-v2 header. The synthetic v1 header above is just
                    // for parsing the old table, not evidence of bundling.
                    if header.is_some_and(|v| v >= 2) {
                        let fields = meta.as_object_mut().unwrap();
                        fields.shift_remove("bundleDependencies");
                    }
                    project_legacy_entry(root, name, dep, meta);
                    pending.push((location, dep));
                }
                pending[start..].reverse();
            }
            for (target, (name, dep)) in targets {
                if let Some(member) = lock.packages.get_mut(&target) {
                    if header.is_some_and(|v| v >= 2) {
                        let fields = member.as_object_mut().unwrap();
                        fields.shift_remove("bundleDependencies");
                    }
                    project_directory_target(root, name, dep, member);
                }
            }
        }
        // #resolveLinks takes the first alias snapshot before reading
        // the live target. Let read_disk_virtual refresh authorized links.
        if legacy {
            lock.hydrate_legacy_root(root, false)?;
            lock.project_legacy_root(&document);
        }
        Ok(lock)
    }

    // #fixDependencies copies pkgMetaKeys only. A live development
    // edge is absent from this record, so #checkRootEdges notices
    // the mismatch and recomputes stale flags during inspection.
    fn project_legacy_root(&mut self, fields: &Value) {
        let Some(meta) = self.packages.get_mut("").and_then(Value::as_object_mut) else {
            return;
        };
        meta.shift_remove("devDependencies");
        // #metaFromLock takes the name from the header. pkgMetaKeys
        // includes version but not name, so a live version wins and
        // a missing live version does not erase the previous one.
        if let Some(name) = fields.get("name") {
            meta.insert("name".into(), name.clone());
        } else {
            meta.shift_remove("name");
        }
        if !meta.get("version").is_some_and(crate::node::truthy) {
            if crate::node::truthy(&fields["version"]) {
                meta.insert("version".into(), fields["version"].clone());
            } else {
                meta.shift_remove("version");
            }
        }
        for flag in ["optional", "dev"] {
            if crate::node::truthy(&fields[flag]) {
                meta.insert(flag.into(), json!(true));
            }
        }
    }
}

// #metaFromLock visits a physical target once with the first link's
// version cleared. Its requires and children were migrated separately.
// Copy only source metadata, never the entire nested dependency table.
fn project_directory_target(root: &Path, name: &str, dep: &Value, member: &mut Value) {
    let mut entry = json!({"version":null});
    for field in ["optional", "dev", "integrity", "resolved", "from"] {
        if let Some(value) = dep.get(field) {
            entry[field] = value.clone();
        }
    }
    if dep["bundled"] == true {
        member["inBundle"] = json!(true);
    }
    project_legacy_entry(root, name, &entry, member);
}

// #metaFromLock tests truthiness before #fixDependencies classifies
// requires and #assignBundles visits children. Keep this coercion local
// to inspection so malformed flags cannot affect installation policy.
fn normalize_inspected_legacy(root: &Path, document: &mut Value) {
    let mut pending = vec![document];
    while let Some(parent) = pending.pop() {
        // #loadAll and #fixDependencies enumerate array indices as
        // ordinary package names. Move the entries into the object
        // form expected by the v1 reader, without cloning subtrees.
        for key in ["dependencies", "requires"] {
            if let Some(Value::Array(entries)) = parent.get_mut(key) {
                let names = std::mem::take(entries)
                    .into_iter()
                    .enumerate()
                    .map(|(index, entry)| (index.to_string(), entry))
                    .collect();
                parent[key] = Value::Object(names);
            }
        }
        let Some(children) = parent
            .get_mut("dependencies")
            .and_then(Value::as_object_mut)
        else {
            continue;
        };
        for (name, child) in children {
            // #metaFromLock returns before copying bundled for an
            // unverified Git version. Clear it before #assignBundles.
            let early_git = crate::node::truthy(&child["bundled"])
                && crate::node::truthy(&child["version"])
                && !crate::node::truthy(&child["integrity"])
                && crate::spec_from_lock::spec_from_lock(name, child, root)
                    .is_some_and(|spec| spec.kind == Kind::Git);
            let Some(fields) = child.as_object_mut() else {
                continue;
            };
            if early_git {
                fields.shift_remove("bundled");
            }
            // Only requires and bundled carry this information in v1.
            // Never mistake stale v2 fields for #fixDependencies or
            // #assignBundles output when projecting the migrated table.
            for key in [
                "devDependencies",
                "optionalDependencies",
                "bundleDependencies",
                "inBundle",
            ] {
                fields.shift_remove(key);
            }
            for flag in ["dev", "optional", "bundled"] {
                if let Some(value) = fields.get_mut(flag) {
                    if crate::node::truthy(value) {
                        *value = Value::Bool(true);
                    } else {
                        fields.shift_remove(flag);
                    }
                }
            }
            if fields.contains_key("dependencies")
                || fields.get("requires").is_some_and(Value::is_array)
            {
                pending.push(child);
            }
        }
    }
}

// Shrinkwrap.#metaFromLock selects the request with specFromLock. With no
// integrity or registry "from", a resolved URL can take precedence over a
// numeric version. An opaque URL then carries no inferred version at all.
fn project_legacy_entry(root: &Path, name: &str, raw: &Value, meta: &mut Value) {
    let mut projected = json!({});
    for flag in ["optional", "dev"] {
        if raw[flag] == true {
            projected[flag] = json!(true);
        }
    }
    // Preserve the raw metadata only for inspection. #metaFromLock
    // tests truthiness when choosing the source, not SRI validity.
    let integrity = crate::node::truthy(&raw["integrity"]);
    if integrity {
        projected["integrity"] = raw["integrity"].clone();
    }
    let Some(spec) = crate::spec_from_lock::spec_from_lock(name, raw, root) else {
        // An unparseable request still carries dependency declarations
        // and flags, but cannot identify a package source.
        finish_projection(meta, projected);
        return;
    };
    // #metaFromLock uses the parsed request even for hosted shortcuts
    // that do not carry a git: prefix. Keep this projection independent
    // from the exact archive pin used during installation.
    if spec.kind == Kind::Git {
        if crate::node::truthy(&raw["version"]) && !integrity {
            let request = Value::String(spec.raw_spec);
            projected["resolved"] = json!(crate::consistent_resolve::consistent_resolve(
                Some(&request),
                root,
                None,
                false,
            ));
        } else if let Some(fetch) = spec.fetch_spec {
            // Other non-registry sources use fetchSpec, not the
            // committish-bearing saveSpec. Shortcuts have no fetchSpec.
            projected["resolved"] = json!(fetch);
        }
        finish_projection(meta, projected);
        return;
    }
    if !matches!(
        spec.kind,
        Kind::Version | Kind::Range | Kind::Tag | Kind::Remote | Kind::Alias | Kind::File
    ) {
        return;
    }
    if !integrity && spec.registry == Some(true) && crate::node::truthy(&raw["version"]) {
        projected["version"] = raw["version"].clone();
    }
    if matches!(spec.kind, Kind::Remote | Kind::File) {
        if let Some(fetch) = spec.fetch_spec.as_deref() {
            let local;
            let url = if spec.kind == Kind::File {
                local = format!("file:{}", crate::relpath::relpath(root, Path::new(fetch)));
                &local
            } else {
                fetch
            };
            projected["resolved"] = json!(url);
            if let Some((real, version)) = archive_version(name, url) {
                projected["version"] = json!(version);
                if real != name {
                    projected["name"] = json!(real);
                }
            }
        }
    } else {
        if crate::node::truthy(&raw["resolved"]) {
            projected["resolved"] = raw["resolved"].clone();
        }
        if projected["version"].is_null() {
            if let Some(alias) = spec.sub_spec {
                projected["name"] = json!(alias.name);
                projected["version"] = json!(alias.fetch_spec);
            } else if spec.kind == Kind::Version {
                projected["version"] = json!(spec.fetch_spec);
            }
        }
    }
    finish_projection(meta, projected);
}

fn finish_projection(meta: &mut Value, mut projected: Value) {
    // The migration has already classified requires and assigned bundles.
    for key in [
        "inBundle",
        "bundleDependencies",
        "dependencies",
        "optionalDependencies",
        "devDependencies",
    ] {
        if let Some(value) = meta.get_mut(key) {
            projected[key] = value.take();
        }
    }
    *meta = projected;
}

// Old links put the directory in version and the target dependencies in
// requires. Reject filesystem paths that cannot be safe project locations
// even before a project directory is available for canonicalization.
fn link_target(source: &str) -> Result<String, Error> {
    let raw = &source["file:".len()..];
    let invalid = || Error::new("EINVALIDLOCATION", source);
    if raw.starts_with('/') || raw.contains(['\\', ':', '\0']) {
        return Err(invalid());
    }
    let mut parts = Vec::<&str>::new();
    for part in raw.split('/') {
        if matches!(part, "" | ".") {
            continue;
        }
        if part.starts_with('.')
            || part.ends_with(['.', ' '])
            || part.eq_ignore_ascii_case("node_modules")
            || part == "~"
        {
            return Err(invalid());
        }
        parts.push(part);
    }
    Ok(parts.join("/"))
}

// A link-root lock rebases only the target subtree. Keep similarly
// prefixed siblings out of both the modern table and the legacy walk.
pub(super) fn package_key<'a>(location: &'a str, base: &str) -> Option<&'a str> {
    if base.is_empty() {
        Some(location)
    } else if location == base {
        Some("")
    } else {
        location.strip_prefix(base)?.strip_prefix('/')
    }
}

// npm/cli 7acc3775 shrinkwrap.js compares only the final section at equal depth.
fn legacy_request_key(location: &str) -> (usize, &str) {
    let mut parts = location.rsplit("node_modules");
    let suffix = parts.next().unwrap_or(location);
    (parts.count(), suffix)
}

// #buildLegacyLockfile serializes relative requests via resolve + relpath.
// Cancel internal parent components only in the legacy requires table.
// Link hydration must still validate the original directory declaration.
fn legacy_requirement(spec: &str) -> String {
    let Some(raw) = spec.strip_prefix("file:") else {
        return spec.to_owned();
    };
    if !raw.contains("/..") || raw.starts_with('/') || raw.contains([':', '\\']) {
        return legacy_spec(spec);
    }
    let mut parts = Vec::new();
    for part in raw.split('/') {
        if part == ".." && parts.last().is_some_and(|last| *last != "..") {
            parts.pop();
        } else if !part.is_empty() && part != "." {
            parts.push(part);
        }
    }
    format!("file:{}", parts.join("/"))
}

fn legacy_spec(spec: &str) -> String {
    let Some(raw) = spec.strip_prefix("file:") else {
        return spec.to_owned();
    };
    if raw.starts_with('/') || raw.contains([':', '\\']) {
        let path = raw.trim_start_matches("./").trim_end_matches('/');
        return format!("file:{path}");
    }
    // npm serializes relative requests without empty or current-directory
    // components. Keep parent components for the local directory validator.
    let mut out = String::with_capacity(spec.len());
    out.push_str("file:");
    for part in raw.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if out.len() > "file:".len() {
            out.push('/');
        }
        out.push_str(part);
    }
    out
}

pub(super) fn hydrate_links(
    root: &Path,
    node: &mut crate::Node,
    packages: &mut Map<String, Value>,
) -> Result<(), Error> {
    if !packages.values().any(|p| p["link"] == true) {
        return Ok(());
    }
    let arb = crate::Arborist::new(root);
    if !node.package["workspaces"].is_null() {
        let members = modpkg_map_workspaces::map_workspaces(&node.package, root, &[])
            .map_err(|e| Error::new(e.code, e.message))?;
        node.load_workspaces(members, root)?;
    }
    // Only a request in the project manifest or a declared workspace may
    // authorize a disk read. Never read a target supplied by the lock alone.
    for edge in node.edges_out.values() {
        let Some(link) = packages.get(&child_location("", &edge.name)) else {
            continue;
        };
        if link["link"] != true || !(edge.spec.starts_with("file:") || edge.spec.starts_with("./"))
        {
            continue;
        }
        if edge.spec == "file:" && edge.name == node.package_name() {
            continue;
        }
        let (target, pkg) = arb.local_package(&edge.spec)?;
        if link["resolved"] != target {
            return Err(Error::new("EINVALIDLOCATION", &target));
        }
        let record = packages
            .get_mut(&target)
            .ok_or_else(|| Error::new("EMISSINGTARGET", &target))?;
        // v1 loses dependency kinds. Use the manifest to recover the kind,
        // retaining locked specs so stale declarations still fail ci.
        let mut requires = Map::new();
        for key in ["dependencies", "devDependencies", "optionalDependencies"] {
            if let Value::Object(deps) = record[key].take() {
                requires.extend(deps);
            }
        }
        let mut meta = super::Shrinkwrap::meta_from_node(
            &crate::Node::new(&target, pkg.clone())?,
            Default::default(),
        )?;
        for key in ["dependencies", "devDependencies", "optionalDependencies"] {
            meta.as_object_mut().unwrap().shift_remove(key);
        }
        for (name, spec) in requires {
            let field = ["optionalDependencies", "dependencies", "devDependencies"]
                .into_iter()
                .find(|k| pkg[*k].get(&name).is_some())
                .unwrap_or("dependencies");
            let declared = &pkg[field][&name];
            meta[field][name] = if declared.as_str().is_some_and(|s| legacy_spec(s) == spec) {
                declared.clone()
            } else {
                spec
            };
        }
        // A manifest refresh supplies declarations, not the historical
        // dependency flags that loadVirtual copies to each alias.
        for flag in ["dev", "optional"] {
            if record[flag] == true {
                meta[flag] = true.into();
            }
        }
        *record = meta;
    }
    Ok(())
}

pub(super) fn migrate(data: &Value) -> Result<Map<String, Value>, Error> {
    use crate::case_insensitive_map::normalize;

    let mut packages = Map::new();
    let mut root = json!({});
    for key in ["name", "version"] {
        if let Some(value) = data.get(key) {
            root[key] = value.clone();
        }
    }
    packages.insert(String::new(), root);
    let mut directory_targets = HashSet::new();
    let mut bundled_children: HashMap<String, Vec<&String>> = HashMap::new();
    let mut pending = vec![(String::new(), data)];
    while let Some((parent, entry)) = pending.pop() {
        let Some(deps) = entry.get("dependencies") else {
            continue;
        };
        let deps = deps
            .as_object()
            .ok_or_else(|| Error::new("EINVALIDLOCK", "Invalid legacy dependencies"))?;
        let start = pending.len();
        let mut bundle_roots = Vec::new();
        for (name, dep) in crate::node::declaration_entries(deps) {
            let loc = child_location(&parent, name);
            let mut meta = dep
                .as_object()
                .ok_or_else(|| Error::new("EINVALIDLOCK", name))?
                .clone();
            meta.shift_remove("dependencies");
            // Legacy entries can carry an exact pin solely in "from".
            // A parsed URL or path never grants permission to fetch a source.
            if !meta.contains_key("version") && !meta.contains_key("resolved") {
                let version = crate::spec_from_lock::spec_from_lock(name, dep, Path::new("."))
                    .filter(|s| s.kind == Kind::Version)
                    .and_then(|s| s.fetch_spec);
                if let Some(version) = version {
                    meta.insert("version".into(), version.into());
                }
            }
            // Legacy Git pins live in "version", though they are requests
            // rather than package versions. Preserve the pin as provenance.
            if let Some(raw) = dep["version"].as_str().filter(|s| {
                s.starts_with("git+") || s.starts_with("git://") || s.starts_with("github:")
            }) {
                let resolved = if raw.starts_with("github:") {
                    modpkg_hosted_git_info::from_url(raw)
                        .map(|host| host.render("sshurl", false, false))
                        .unwrap_or_else(|| raw.to_owned())
                } else {
                    raw.to_owned()
                };
                meta.shift_remove("version");
                meta.insert("resolved".into(), resolved.into());
            } else if dep["version"].as_str().is_some_and(|s| {
                s.contains("://") && !s.starts_with("https://") && !s.starts_with("http://")
            }) && crate::spec_from_lock::spec_from_lock(name, dep, Path::new("."))
                .is_none()
            {
                meta.shift_remove("version");
                meta.shift_remove("resolved");
            }
            if let Some(bundled) = meta.shift_remove("bundled") {
                meta.insert("inBundle".into(), bundled);
            }
            if let Some(url) = dep["version"]
                .as_str()
                .filter(|v| v.starts_with("https://") || v.starts_with("http://"))
            {
                meta.shift_remove("version");
                meta.insert("resolved".into(), url.into());
                if let Some((real, version)) = archive_version(name, url) {
                    meta.insert("version".into(), version.into());
                    if &real != name {
                        meta.insert("name".into(), real.into());
                    }
                }
            }
            if let Some(raw) = dep["version"].as_str().filter(|v| v.starts_with("npm:")) {
                // npm-package-arg distinguishes a scope marker from a
                // version separator and supplies "*" for bare aliases.
                let (real, version) = resolve(Some(name), raw, Path::new("."))
                    .ok()
                    .and_then(|spec| spec.sub_spec)
                    .and_then(|alias| alias.name.zip(alias.fetch_spec))
                    .ok_or_else(|| Error::new("EINVALIDLOCK", "Invalid alias"))?;
                meta.insert("name".into(), real.into());
                meta.insert("version".into(), version.into());
            }
            // A legacy local spec need not have a file: prefix.
            // Apply the same path validation and manifest-based read
            // authorization as an explicitly prefixed local dependency.
            let raw = dep["version"].as_str().unwrap_or_default();
            let relative;
            let source = if raw.starts_with("./")
                && crate::spec_from_lock::spec_from_lock(name, dep, Path::new(".")).is_some_and(
                    |spec| {
                        matches!(spec.kind, Kind::Directory | Kind::File) && spec.raw_spec == raw
                    },
                ) {
                relative = format!("file:{raw}");
                relative.as_str()
            } else {
                raw
            };
            if let Some(path) = source.strip_prefix("file:") {
                if !is_tarball(source) {
                    // A legacy alias may point at another, independently
                    // declared top-level slot. Do not synthesize an empty
                    // target or consult the filesystem for such aliases.
                    let candidate = path.strip_prefix("./").unwrap_or(path);
                    let sibling = candidate
                        .strip_prefix("node_modules/")
                        .is_some_and(|other| {
                            other != name
                                && deps
                                    .get(other)
                                    .and_then(|p| p["version"].as_str())
                                    .is_some_and(|v| modpkg_node_semver::SemVer::parse(v).is_ok())
                                && resolve(Some(other), "*", Path::new(".")).is_ok()
                        });
                    if parent.is_empty() && sibling {
                        packages.insert(loc, json!({"resolved":candidate, "link":true}));
                        continue;
                    }
                    // npm v1 recorded an archive's nested link as a
                    // project-relative file: URL. Keep it as metadata only.
                    if !parent.is_empty()
                        && entry["requires"][name] == source
                        && path.starts_with("node_modules/")
                    {
                        if let Some(leaf) = path.strip_prefix(&format!("{parent}/")) {
                            let mut probe = Map::new();
                            let mut owner = packages[&parent].clone();
                            owner["dependencies"] = json!({(name):format!("file:{leaf}")});
                            probe.insert(parent.clone(), owner);
                            probe.insert(loc.clone(), json!({"resolved":path,"link":true}));
                            probe.insert(path.into(), json!({"name":name}));
                            if crate::arborist::archive_links::record(&probe, &loc) {
                                packages[&parent]["requires"][name] = format!("file:{leaf}").into();
                                packages.insert(loc, json!({"resolved":path,"link":true}));
                                packages.insert(path.into(), json!({"name":name}));
                                continue;
                            }
                        }
                    }
                    let target = link_target(source)?;
                    if target.is_empty() && data["name"] != name.as_str() {
                        return Err(Error::new("EINVALIDLOCATION", source));
                    }
                    packages.insert(loc, json!({"resolved":target, "link":true}));
                    // #metaFromLock creates the physical record once.
                    // A second alias must not replace the first requires
                    // map or erase its dev/optional relationship.
                    if !target.is_empty() && !packages.contains_key(&target) {
                        let mut member = crate::Node::new(&target, json!({}))?.package;
                        for flag in ["dev", "optional"] {
                            if dep[flag] == true {
                                member[flag] = true.into();
                            }
                        }
                        if let Some(requires) = dep.get("requires") {
                            member["requires"] = requires.clone();
                        }
                        directory_targets.insert(target.clone());
                        packages.insert(target.clone(), member);
                    }
                    // The target record is shared, but each alias can
                    // supply further children. A later child declaration
                    // at the same location supersedes the earlier one.
                    if !target.is_empty() && dep.get("dependencies").is_some() {
                        pending.push((target, dep));
                    }
                    continue;
                }
                if path.starts_with('/')
                    || path.contains(['\\', ':', '\0'])
                    || path.split('/').any(|segment| segment == "~")
                {
                    return Err(Error::new("EINVALIDLOCATION", source));
                }
                let normalized = format!(
                    "file:{}",
                    path.split('/')
                        .filter(|part| !matches!(*part, "" | "."))
                        .collect::<Vec<_>>()
                        .join("/")
                );
                meta.shift_remove("version");
                meta.insert("resolved".into(), normalized.into());
                if let Some((_, version)) = archive_version(name, source) {
                    meta.insert("version".into(), version.into());
                }
            }
            // #assignBundles visits children in package order, after
            // #fixDependencies has classified the parent's requires.
            if !parent.is_empty()
                && packages[&parent]["inBundle"] != true
                && meta.get("inBundle").is_some_and(|flag| flag == true)
            {
                bundle_roots.push(name);
            }
            packages.insert(loc.clone(), Value::Object(meta));
            pending.push((loc, dep));
        }
        // Process each branch in declaration order despite the LIFO stack.
        pending[start..].reverse();
        if let Some(previous) = bundled_children.get_mut(&parent) {
            previous.retain(|name| !deps.contains_key(*name));
        }
        if !bundle_roots.is_empty() {
            bundled_children
                .entry(parent)
                .or_default()
                .extend(bundle_roots);
        }
    }
    let mut archive_children: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut nested_archives = HashSet::new();
    let locations: Vec<_> = packages.keys().cloned().collect();
    for loc in locations {
        let Some(requires) = packages[&loc]
            .as_object_mut()
            .and_then(|m| m.shift_remove("requires"))
        else {
            continue;
        };
        let Some(fields) = requires.as_object() else {
            continue;
        };
        let mut candidates = bundled_children.remove(&loc).unwrap_or_default();
        let mut active = HashSet::new();
        for (name, spec) in fields {
            let mut parent = loc.as_str();
            let dep = loop {
                let child = child_location(parent, name);
                if let Some(found) = packages.get(&child) {
                    // Legacy file versions are relative to the requester. A
                    // directory link uses its target as the base, while a
                    // tarball uses its containing directory.
                    // Record links before resolving them, since hoisted
                    // entries may precede their parents in the table.
                    if let Some(raw) = spec.as_str().filter(|s| is_tarball(s)) {
                        let local = directory_targets.contains(&loc)
                            || packages[&loc]["resolved"].as_str().is_some_and(is_tarball);
                        if local && found["resolved"].as_str().is_some_and(is_tarball) {
                            nested_archives.insert(child.clone());
                            archive_children
                                .entry(loc.clone())
                                .or_default()
                                .push((child, raw.to_owned()));
                        }
                    }
                    break Some(found);
                }
                if parent.is_empty() {
                    break None;
                }
                // #resolveMetaNode walks filesystem ancestors, not just
                // package parents. A nested directory link can inherit
                // an outer directory's dependency before the root copy.
                parent = parent.rsplit_once('/').map_or("", |(p, _)| p);
            };
            let field = if dep.is_some_and(|target| target["optional"] == true)
                && packages[&loc]["optional"] != true
            {
                "optionalDependencies"
            } else if dep.is_some_and(|target| target["dev"] == true)
                && packages[&loc]["dev"] != true
            {
                "devDependencies"
            } else {
                "dependencies"
            };
            packages[&loc][field][name] = spec.clone();
            // The legacy lookup above is exact. Node.edgesOut.has() is
            // case insensitive and ignores dev-only edges below a top.
            if !candidates.is_empty()
                && (field != "devDependencies" || directory_targets.contains(&loc))
            {
                active.insert(normalize(name));
            }
        }
        candidates.retain(|name| active.contains(&normalize(name)));
        if !candidates.is_empty() {
            packages[&loc]["bundleDependencies"] = json!(candidates);
        }
    }
    let mut pending: Vec<_> = archive_children
        .keys()
        .filter(|loc| !nested_archives.contains(*loc))
        .cloned()
        .collect();
    while let Some(loc) = pending.pop() {
        for (child, raw) in archive_children.remove(&loc).unwrap_or_default() {
            let source = archive_request(&loc, &packages[&loc], &raw)
                .ok_or_else(|| Error::new("EINVALIDLOCATION", &raw))?;
            let current = packages[&child]["resolved"].as_str().unwrap_or_default();
            if current != source
                && (!nested_archives.contains(&child)
                    || current
                        != format!(
                            "file:{}",
                            raw.trim_start_matches("file:").trim_start_matches("./")
                        ))
            {
                return Err(Error::new("EINVALIDLOCK", &child));
            }
            if nested_archives.remove(&child) {
                packages[&child]["resolved"] = source.into();
                pending.push(child);
            }
        }
    }
    // Only archive-relative requests can consume parent components. A
    // standalone or disconnected legacy file must never leave the project.
    if let Some(source) = packages
        .values()
        .filter_map(|p| p["resolved"].as_str())
        .filter_map(|s| s.strip_prefix("file:"))
        .find(|s| s.split('/').any(|segment| segment == ".."))
    {
        return Err(Error::new("EINVALIDLOCATION", source));
    }
    Ok(packages)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LockProjection {
    Install,
    Linked,
    Inspection,
}

impl Tree {
    pub fn lockfile(&self) -> Result<Value, Error> {
        self.lockfile_with_version(None)
    }

    pub fn lockfile_with_version(&self, requested: Option<u64>) -> Result<Value, Error> {
        if self.projects_loaded_flags() || self.inventory.display_ancestors {
            self.project_lockfile(requested, false, LockProjection::Inspection)
        } else {
            self.lockfile_for_install(requested, false)
        }
    }

    pub fn lockfile_for_install(
        &self,
        requested: Option<u64>,
        omit_registry_resolved: bool,
    ) -> Result<Value, Error> {
        self.lockfile_for_strategy(requested, omit_registry_resolved, false)
    }

    pub(crate) fn lockfile_for_strategy(
        &self,
        requested: Option<u64>,
        omit_registry_resolved: bool,
        linked: bool,
    ) -> Result<Value, Error> {
        let projection = if linked {
            LockProjection::Linked
        } else {
            LockProjection::Install
        };
        self.project_lockfile(requested, omit_registry_resolved, projection)
    }

    pub(super) fn project_lockfile(
        &self,
        requested: Option<u64>,
        omit_registry_resolved: bool,
        projection: LockProjection,
    ) -> Result<Value, Error> {
        if requested.is_some_and(|v| !(1..=3).contains(&v)) {
            return Err(Error::new(
                "ELOCKFILEVERSION",
                "Expected lockfile version 1, 2 or 3",
            ));
        }
        // Reuse the same graph flags in both tables. A modern link
        // row has no flags and its shared target cannot stand in for it.
        let flags = if projection == LockProjection::Inspection {
            self.projection_flags()?
        } else {
            self.calc_dep_flags(crate::Flags::default())
        };
        let table = PackageTable::Public;
        let mut lock = self.package_table_with_flags(table, flags.len(), |loc| Some(flags[loc]))?;
        // Linked installs unpack child packages with the parent. Keep
        // explicit archive members from an existing hoisted lock, but do
        // not introduce new records for freshly inspected bundled children.
        if projection == LockProjection::Linked {
            if let Some(packages) = lock["packages"].as_object_mut() {
                packages.retain(|loc, _| {
                    self.original
                        .as_ref()
                        .is_some_and(|old| old.packages.contains_key(loc))
                        || !self
                            .inventory
                            .get(loc)
                            .is_some_and(|n| self.is_archive_member(n))
                });
            }
        }
        let version = if self.inventory.iter().any(|(_, node)| {
            node.package.get("patched").is_some()
                || node.package.get("packageExtensionsApplied").is_some()
        }) || lock["packages"][""].get("packageExtensionsHash").is_some()
            // npm retains an existing v4 lock even after its last rule is removed.
            || (requested.is_none() && self.original.as_ref().is_some_and(|old| old.version == 4))
        {
            4
        } else if let Some(version) = requested {
            version
        } else if self.original.as_ref().is_some_and(|sw| sw.version == 2) {
            2
        } else {
            3
        };
        lock["lockfileVersion"] = version.into();
        if version < 3 {
            // A legacy entry may need the original URL as its version,
            // even if the modern table omits that same resolution.
            let deps = if projection == LockProjection::Inspection {
                self.actual_legacy_dependencies(&lock["packages"], Some(&flags))?
            } else {
                self.legacy_dependencies(&lock["packages"], omit_registry_resolved, &flags)?
            };
            if !deps.is_empty() {
                lock["dependencies"] = Value::Object(deps);
            }
        }
        if version == 1 {
            lock.as_object_mut().unwrap().shift_remove("packages");
        } else if omit_registry_resolved {
            self.omit_registry_urls(&mut lock);
        }
        Ok(lock)
    }

    /// Remove registry resolutions in place from the modern packages table,
    /// preserving link targets and custom fields in an existing lock.
    pub fn omit_registry_urls(&self, lock: &mut Value) {
        for loc in self.registry_resolutions() {
            let entry = lock["packages"].get_mut(loc);
            if let Some(meta) = entry.and_then(Value::as_object_mut) {
                meta.shift_remove("resolved");
            }
        }
    }

    pub(super) fn registry_resolutions(&self) -> impl Iterator<Item = &str> {
        // Shrinkwrap.metaFromNode uses Node.isRegistryDependency, not
        // the scheme of a recorded resolution. Every incoming request
        // counts, even an invalid one. Fetch authorization is separate.
        self.inventory.iter().filter_map(|(loc, node)| {
            let registry = node.target.is_none()
                && node.package["resolved"].is_string()
                && self.is_registry_dependency(node);
            registry.then_some(loc)
        })
    }

    // The v2 packages table records physical locations. Its legacy tree
    // descends through each link target, even when that target's children
    // are physically shallower than the link. A target may be shared by
    // several branches, so only ancestors on the current path stop descent.
    pub(super) fn actual_legacy_dependencies(
        &self,
        packages: &Value,
        flags: Option<&indexmap::IndexMap<&str, crate::Flags>>,
    ) -> Result<Map<String, Value>, Error> {
        self.walk_legacy_dependencies(packages, false, false, flags, "")
    }

    pub(super) fn walk_legacy_dependencies(
        &self,
        packages: &Value,
        strict: bool,
        omit_resolved: bool,
        flags: Option<&indexmap::IndexMap<&str, crate::Flags>>,
        base: &str,
    ) -> Result<Map<String, Value>, Error> {
        struct Frame<'a> {
            target: &'a str,
            name: &'a str,
            entry: Value,
            dependencies: Map<String, Value>,
            children: std::slice::Iter<'a, &'a crate::Node>,
        }

        let mut children: HashMap<&str, Vec<&crate::Node>> = HashMap::new();
        for (location, node) in self.inventory.iter() {
            let Some(parent) = node.in_node_modules() else {
                continue;
            };
            let Some(key) = package_key(location, base) else {
                continue;
            };
            if packages.get(key).is_some() || !self.is_archive_member(node) {
                children.entry(parent).or_default().push(node);
            }
        }
        // The installer must still reject a child whose parent is
        // missing. Inspection can omit disconnected physical subtrees.
        let mut unseen: HashSet<_> = if strict {
            children.keys().copied().collect()
        } else {
            HashSet::new()
        };
        let installed = |path: &str| children.get(path).map(Vec::as_slice).unwrap_or_default();
        let mut stack = vec![Frame {
            target: base,
            name: "",
            entry: Value::Null,
            dependencies: Map::new(),
            children: installed(base).iter(),
        }];
        loop {
            let current = stack.len() - 1;
            if let Some(&node) = stack[current].children.next() {
                let target = node.target.as_deref().unwrap_or(&node.location);
                // As in buildLegacyLockfile, test the path before adding
                // the current parent. A root self-link is expanded once.
                if stack[..current].iter().any(|frame| frame.target == target) {
                    continue;
                }
                let depender = self
                    .inventory
                    .get(target)
                    .ok_or_else(|| Error::new("EINVALIDLOCK", target))?;
                stack.push(Frame {
                    target,
                    name: &node.name,
                    entry: self.legacy_entry(packages, node, depender, omit_resolved, flags, base),
                    dependencies: Map::new(),
                    children: installed(target).iter(),
                });
                continue;
            }
            let mut frame = stack.pop().unwrap();
            unseen.remove(frame.target);
            frame.dependencies.sort_keys();
            let Some(parent) = stack.last_mut() else {
                if !unseen.is_empty() {
                    return Err(Error::new(
                        "EINVALIDLOCK",
                        "Missing parent for nested dependency",
                    ));
                }
                return Ok(frame.dependencies);
            };
            if !frame.dependencies.is_empty() {
                frame.entry["dependencies"] = Value::Object(frame.dependencies);
            }
            parent.dependencies.insert(frame.name.into(), frame.entry);
        }
    }

    fn legacy_entry(
        &self,
        packages: &Value,
        node: &crate::Node,
        depender: &crate::Node,
        omit_resolved: bool,
        flags: Option<&indexmap::IndexMap<&str, crate::Flags>>,
        base: &str,
    ) -> Value {
        let location = node.location.as_str();
        let meta = &packages[package_key(location, base).unwrap_or(location)];
        let mut legacy = json!({});
        if let Some(target) = &node.target {
            let dest = if base.is_empty() {
                target.as_str()
            } else {
                meta["resolved"].as_str().unwrap_or(target)
            };
            legacy["version"] = format!("file:{dest}").into();
            // #buildLegacyLockfile reads node.extraneous, not
            // node.target.extraneous. Only an externally supplied
            // package table needs the loadVirtual target fallback.
            let extraneous = match flags {
                Some(flags) => flags[location].extraneous,
                None => packages[target]["extraneous"] == true,
            };
            if extraneous {
                legacy["extraneous"] = true.into();
            }
        } else {
            // buildLegacyLockfile selects the nearest incoming declaration.
            // A direct tarball stores its URL in version even if its path
            // also looks like a registry distribution URL.
            let git = meta["resolved"]
                .as_str()
                .filter(|url| crate::dep_valid::is_git(url));
            let request = node
                .edges_in
                .iter()
                .filter_map(|(from, name)| self.inventory.get(from)?.edges_out.get(name))
                .filter(|edge| self.edge_valid(edge))
                .min_by(|a, b| {
                    let (ad, an) = legacy_request_key(&a.from);
                    let (bd, bn) = legacy_request_key(&b.from);
                    ad.cmp(&bd)
                        .then_with(|| crate::printable::compare_english(an, bn))
                })
                .and_then(|edge| {
                    resolve(
                        Some(&edge.name),
                        if is_tarball(&edge.raw_spec) {
                            &edge.raw_spec
                        } else {
                            &edge.spec
                        },
                        Path::new("."),
                    )
                    .ok()
                })
                .or_else(|| {
                    // Without a valid requester npm falls back to the
                    // recorded resolution for file and remote archives.
                    let pin = meta["resolved"].as_str()?;
                    modpkg_npm_package_arg::npa(pin, Path::new("."))
                        .ok()
                        .filter(|r| matches!(r.kind, Kind::File | Kind::Remote))
                });
            let archive = request
                .as_ref()
                .filter(|r| matches!(r.kind, Kind::File | Kind::Remote))
                .and_then(|r| r.save_spec.as_deref());
            if let Some(url) = archive {
                legacy["version"] = url.into();
            } else if let Some(pin) = git {
                // npm v6 recorded the immutable Git source as the version.
                // "from" is descriptive only, never a replacement for the pin.
                legacy["version"] = pin.into();
                legacy["from"] = request.as_ref().map_or(pin, |r| r.raw.as_str()).into();
            } else if let Some(version) = node.legacy_registry_version() {
                legacy["version"] = version;
            }
            // #buildLegacyLockfile checks the pin separately from
            // the winning request. A valid range can point at a file
            // without turning its local path into a registry resolution.
            let pin = meta["resolved"].as_str();
            if !omit_resolved
                && archive.is_none()
                && git.is_none()
                && request.as_ref().is_none_or(|r| r.kind != Kind::Directory)
                && pin.is_none_or(|s| !s.starts_with("file:"))
            {
                if let Some(resolved) = meta.get("resolved") {
                    legacy["resolved"] = resolved.clone();
                }
            }
            for key in [
                "integrity",
                "dev",
                "optional",
                "peer",
                "devOptional",
                "extraneous",
            ] {
                if let Some(value) = meta.get(key) {
                    legacy[key] = value.clone();
                }
            }
            // Root bundle members still need installation. Only another
            // package's bundle supplies the bytes of a legacy dependency.
            if meta["inBundle"] == true && self.in_dependency_bundle(node) {
                legacy["bundled"] = true.into();
            }
        }
        if !depender.edges_out.is_empty() {
            let mut requires: Map<String, Value> = depender
                .edges_out
                .iter()
                .filter(|(_, e)| !e.peer())
                .map(|(name, e)| {
                    let spec = if is_tarball(&e.raw_spec) {
                        &e.raw_spec
                    } else {
                        &e.spec
                    };
                    (name.clone(), legacy_requirement(spec).into())
                })
                .collect();
            requires.sort_keys();
            legacy["requires"] = Value::Object(requires);
        }
        legacy
    }

    fn legacy_dependencies(
        &self,
        packages: &Value,
        omit_resolved: bool,
        flags: &indexmap::IndexMap<&str, crate::Flags>,
    ) -> Result<Map<String, Value>, Error> {
        let mut children = Map::new();
        let mut locations: Vec<_> = self
            .inventory
            .iter()
            .filter(|(loc, node)| {
                !node.is_top() && (packages.get(*loc).is_some() || !self.is_archive_member(node))
            })
            .collect();
        // A bottom-up projection consumes each subtree once. Multiple
        // links to one target need a copy per branch. For nested links,
        // physical depth can also invert parent/child order entirely.
        let mut targets = HashSet::new();
        if locations.iter().any(|(_, node)| {
            node.target.as_deref().is_some_and(|target| {
                node.in_node_modules() != Some("")
                    || crate::node::package_parent(target).is_some()
                    || !targets.insert(target)
            })
        }) {
            return self.walk_legacy_dependencies(packages, true, omit_resolved, Some(flags), "");
        }
        // Descendants of a workspace are physically under its target, but
        // serialized as children of the link in v1.
        locations.sort_by_key(|(loc, _)| {
            std::cmp::Reverse(
                loc.matches("node_modules/").count()
                    + usize::from(!loc.starts_with("node_modules/")),
            )
        });
        let mut root_link = None;
        for (location, node) in locations {
            if node.target.as_deref() == Some("") {
                root_link = Some(node.name.clone());
            }
            let depender = node
                .target
                .as_ref()
                .and_then(|t| self.inventory.get(t))
                .unwrap_or(node);
            let mut legacy =
                self.legacy_entry(packages, node, depender, omit_resolved, Some(flags), "");
            if let Some(mut nested) = (!depender.location.is_empty())
                .then(|| children.shift_remove(&depender.location))
                .flatten()
            {
                if let Some(map) = nested.as_object_mut() {
                    map.sort_keys();
                }
                legacy["dependencies"] = nested;
            }
            let parent = location
                .rsplit_once("/node_modules/")
                .map_or("", |(path, _)| path);
            children.entry(parent).or_insert_with(|| json!({}))[&node.name] = legacy;
        }
        let root = children.shift_remove("").unwrap_or_else(|| json!({}));
        if !children.is_empty() {
            return Err(Error::new(
                "EINVALIDLOCK",
                "Missing parent for nested dependency",
            ));
        }
        let mut result = root.as_object().unwrap().clone();
        result.sort_keys();
        // The root may itself be linked from a workspace. npm repeats
        // its direct children once and skips the already-visited target.
        if let Some(name) = root_link {
            let mut nested = result.clone();
            nested.shift_remove(&name);
            if !nested.is_empty() {
                result[&name]["dependencies"] = Value::Object(nested);
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::archive_version;

    // npm/cli@7acc3775 lib/shrinkwrap.js #metaFromLock, verified with
    // npm 11.21.3 Shrinkwrap.load. The opaque URL provides no version.
    #[test]
    fn inspected_registry_metadata_uses_legacy_truthiness() {
        use serde_json::json;
        use std::path::Path;

        let project = |entry: &serde_json::Value| {
            let mut meta = json!({});
            super::project_legacy_entry(Path::new("."), "x", entry, &mut meta);
            meta
        };
        let url = "https://example.test/x.tgz";
        for value in [json!(false), json!(""), json!(0), json!(null)] {
            let source = json!({"version":"1.0.0","resolved":value});
            assert_eq!(project(&source), json!({"version":"1.0.0"}));
            let opaque = json!({"version":"1.0.0","integrity":value,"resolved":url});
            assert_eq!(project(&opaque), json!({"resolved":url}));
        }
        for value in [json!(true), json!(1), json!([]), json!({})] {
            let entry = json!({"version":"1.0.0","resolved":value});
            assert_eq!(project(&entry), entry);
            let pin = json!({"version":"1.0.0","integrity":value,"resolved":url});
            assert_eq!(project(&pin), pin);
            let malformed = json!({"version":value,"resolved":url});
            assert_eq!(project(&malformed), json!({}));
        }
    }

    // npm/cli 7acc3775 lib/arborist/load-virtual.js #assignBundles.
    // npm 11.21.3 walks the legacy children and checks parent.edgesOut.
    #[test]
    fn legacy_bundle_roots_follow_child_order_and_exclude_dev_only_edges() {
        use crate::Shrinkwrap;
        use serde_json::json;

        for dev in [false, true] {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":1,
                "dependencies":{"host":{
                    "version":"1.0.0",
                    "requires":{"alpha":"1","beta":"1","gamma":"1","10":"1","2":"1"},
                    "dependencies":{
                        "beta":{"version":"1.0.0","bundled":true},
                        "gamma":{"version":"1.0.0","bundled":true,"optional":true},
                        "alpha":{"version":"1.0.0","bundled":true,"dev":dev},
                        "10":{"version":"1.0.0","bundled":true},
                        "2":{"version":"1.0.0","bundled":true},
                        "extra":{"version":"1.0.0","bundled":true}
                    }
                }}
            }))
            .unwrap();
            let host = &lock.packages["node_modules/host"];
            let expected = if dev {
                json!(["2", "10", "beta", "gamma"])
            } else {
                json!(["2", "10", "beta", "gamma", "alpha"])
            };
            assert_eq!(host["bundleDependencies"], expected);
            assert_eq!(host["optionalDependencies"]["gamma"], "1");
            assert_eq!(host["devDependencies"]["alpha"].is_string(), dev);
        }
    }

    // npm/cli 7acc3775 test/arborist/load-virtual.js "do not bundle
    // the entire universe". Use the active edge after exact legacy
    // lookup, then retain the spelling of the physical bundled child.
    #[test]
    fn legacy_bundle_assignment_uses_the_normalized_active_edge() {
        use crate::Shrinkwrap;
        use serde_json::json;

        for (request, child) in [("foo", "Foo"), ("Foo", "foo"), ("foo", "Ｆｏｏ")] {
            for hoisted_dev in [false, true] {
                let mut deps = json!({"host":{
                    "version":"1.0.0","requires":{(request):"1"},
                    "dependencies":{(child):{"version":"1.0.0","dev":true,"bundled":true}}
                }});
                if hoisted_dev {
                    deps[request] = json!({"version":"1.0.0","dev":true});
                }
                let data = json!({"lockfileVersion":1,"requires":true,"dependencies":deps});
                let lock = Shrinkwrap::from_json(data).unwrap();
                let host = &lock.packages["node_modules/host"];
                if hoisted_dev {
                    assert_eq!(host["devDependencies"][request], "1");
                    assert!(host.get("bundleDependencies").is_none());
                } else {
                    assert_eq!(host["dependencies"][request], "1");
                    assert_eq!(host["bundleDependencies"], json!([child]));
                }
            }
        }
    }

    // npm/cli 7acc3775 lib/shrinkwrap.js #metaFromLock and
    // lib/arborist/load-virtual.js #loadLink. Multiple v1 aliases share
    // the first target's flags before and after manifest hydration.
    #[test]
    fn legacy_directory_aliases_keep_the_first_target_flags_and_requests() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;
        use std::fs;

        for flag in ["dev", "optional"] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let pkg = json!({"name":"root","dependencies":{"foo":"file:lib","bar":"file:lib"}});
            let lock = json!({
                "lockfileVersion":1,"requires":true,"dependencies":{
                    "foo":{"version":"file:lib",(flag):true,"requires":{"dep":"1"}},
                    "bar":{"version":"file:lib","requires":{"other":"1"}},
                    "dep":{"version":"1.0.0",(flag):true}
                }
            });
            let parsed = Shrinkwrap::from_json(lock.clone()).unwrap();
            assert_eq!(parsed.packages["lib"][flag], true);
            assert_eq!(parsed.packages["lib"]["dependencies"], json!({"dep":"1"}));
            fs::create_dir(root.join("lib")).unwrap();
            fs::write(root.join("package.json"), pkg.to_string()).unwrap();
            fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
            fs::write(
                root.join("lib/package.json"),
                r#"{"name":"lib","version":"1.0.0","dependencies":{"dep":"1"}}"#,
            )
            .unwrap();
            let tree = Arborist::new(root).load_virtual().unwrap();
            let flags = tree.virtual_flags().unwrap();
            for loc in ["lib", "node_modules/foo", "node_modules/bar"] {
                assert_eq!(flags[loc].dev, flag == "dev");
                assert_eq!(flags[loc].optional, flag == "optional");
            }
        }
    }

    // npm/cli@7acc3775 shrinkwrap.js #fixDependencies and load-virtual.js
    // #checkRootEdges. npm 11.21.3 recalculates a missing dev flag when
    // only the legacy dependencies table is present, even under v2 or v3.
    #[test]
    fn legacy_inspection_recalculates_live_development_paths() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;
        use std::fs;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = json!({"name":"root","devDependencies":{"a":"1"}});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        for version in [1, 2, 3] {
            let data = json!({
                "lockfileVersion":version,"requires":true,"dependencies":{
                    "a":{"version":"1.0.0","requires":{"b":"1"}},
                    "b":{"version":"1.0.0"}
                }
            });
            fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
            let lock = Shrinkwrap::load_for_inspection(root).unwrap();
            assert!(lock.packages[""].get("devDependencies").is_none());
            let tree = Arborist::new(root)
                .load_inspection_tree(lock, Some(pkg.clone()))
                .unwrap();
            assert!(tree.flags_suspect(true).unwrap());
            let flags = tree.virtual_flags().unwrap();
            assert!(flags["node_modules/a"].dev);
            assert!(flags["node_modules/b"].dev);
            if version == 1 {
                let direct = Arborist::new(root).load_virtual().unwrap();
                assert!(direct.flags_suspect(true).unwrap());
                assert_eq!(direct.virtual_flags().unwrap(), flags);
                let install = Shrinkwrap::load(root).unwrap();
                assert_eq!(install.packages[""]["devDependencies"]["a"], "1");
            }
        }
    }

    // npm/cli@7acc3775 lib/shrinkwrap.js ancientLockfile and
    // load-virtual.js #checkRootEdges. Only a falsy pre-v2 requires
    // suppresses recalculation when the manifest adds a dev edge.
    #[test]
    fn original_legacy_header_controls_flag_recalculation() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;
        use std::fs;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = json!({"name":"root","devDependencies":{"a":"1"}});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        for (version, requires, ancient) in [
            (1, json!(false), true),
            (1, json!(null), true),
            (1, json!({}), false),
            (1, json!([]), false),
            (1, json!("false"), false),
            (2, json!(false), false),
            (3, json!(null), false),
        ] {
            let data = json!({
                "lockfileVersion":version,"requires":requires,
                "dependencies":{"a":{"version":"1.0.0"}}
            });
            fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
            let lock = Shrinkwrap::load_for_inspection(root).unwrap();
            assert_eq!(lock.ancient, ancient);
            let arb = Arborist::new(root);
            let tree = arb.load_inspection_tree(lock, Some(pkg.clone())).unwrap();
            assert_eq!(tree.flags_suspect(true).unwrap(), !ancient);
            let flags = tree.virtual_flags().unwrap();
            assert_eq!(flags["node_modules/a"].dev, !ancient);
            if version == 1 {
                let direct = arb.load_virtual().unwrap();
                assert_eq!(direct.virtual_flags().unwrap(), flags);
            }
        }
    }

    // npm/cli@7acc3775 #metaFromLock and #fixDependencies. The virtual
    // root still uses the manifest identity, independently of root metadata.
    #[test]
    fn inspected_legacy_header_and_live_manifest_have_distinct_names() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;
        use std::fs;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for named in [false, true] {
            let mut data = json!({
                "lockfileVersion":1,"requires":true,"version":"1.0.0",
                "dependencies":{},"optional":true,"dev":true
            });
            if named {
                data["name"] = json!("locked");
            }
            fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
            for live in [false, true] {
                let mut pkg = json!({"name":"real","license":{"type":"ISC"}});
                if live {
                    pkg["version"] = json!("2.0.0");
                }
                fs::write(root.join("package.json"), pkg.to_string()).unwrap();
                let lock = Shrinkwrap::load_for_inspection(root).unwrap();
                let header = &lock.packages[""];
                assert_eq!(header.get("name"), data.get("name"));
                assert_eq!(header["version"], if live { "2.0.0" } else { "1.0.0" });
                assert_eq!(header["license"], "ISC");
                assert_eq!(header["optional"], true);
                assert_eq!(header["dev"], true);
                let tree = Arborist::new(root).load_virtual().unwrap();
                assert_eq!(tree.root().unwrap().package_name(), "real");
            }
        }
    }

    // npm/cli@7acc3775 lib/shrinkwrap.js #metaFromLock. npm 11.21.3
    // projects the first alias with version:null, retaining its metadata.
    #[test]
    fn inspected_directory_metadata_belongs_to_the_first_link() {
        use crate::Shrinkwrap;
        use serde_json::json;
        use std::fs;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("package-lock.json");
        let url = "https://example.test/x-2.0.0.tgz";
        for raw in [
            json!({}),
            json!({"integrity":"sha512-one"}),
            json!({"integrity":"sha512-one","resolved":url}),
            json!({"bundled":true}),
            json!({"dev":true,"optional":true,"integrity":"sha512-one"}),
        ] {
            let mut first = raw.clone();
            first["version"] = json!("file:lib");
            first["requires"] = json!({"dep":"1"});
            let data = json!({
                "lockfileVersion":1,"requires":true,"dependencies":{
                    "x":first,
                    "y":{"version":"file:lib","integrity":"sha512-two"},
                    "dep":{"version":"1.0.0"}
                }
            });
            fs::write(&file, data.to_string()).unwrap();
            let lock = Shrinkwrap::load_for_inspection(root).unwrap();
            let mut expected = raw;
            if expected["bundled"] == true {
                expected = json!({"inBundle":true});
            }
            if expected["resolved"] == url {
                expected["version"] = json!("2.0.0");
            }
            expected["dependencies"] = json!({"dep":"1"});
            assert_eq!(lock.packages["lib"], expected);
            for slot in ["node_modules/x", "node_modules/y"] {
                assert_eq!(lock.packages[slot], json!({"link":true,"resolved":"lib"}));
            }
        }
    }

    // npm/cli 7acc3775 load-virtual.js #resolveLinks. npm 11.21.3
    // preserves the locked integrity only on the first link snapshot.
    #[test]
    fn authorized_live_target_supersedes_the_projected_legacy_record() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;
        use std::fs;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let data = json!({
            "lockfileVersion":1,"requires":true,"dependencies":{
                "x":{"version":"file:lib","integrity":"sha512-one"}
            }
        });
        fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
        let project = json!({"name":"root","dependencies":{"x":"file:lib"}});
        fs::write(root.join("package.json"), project.to_string()).unwrap();
        fs::create_dir(root.join("lib")).unwrap();
        let live = json!({"name":"x","version":"3.0.0"});
        fs::write(root.join("lib/package.json"), live.to_string()).unwrap();
        let inspected = Shrinkwrap::load_for_inspection(root).unwrap();
        let installed = Shrinkwrap::load(root).unwrap();
        let member = &installed.packages["lib"];
        assert_eq!(member["version"], "3.0.0");
        assert!(member.get("integrity").is_none());

        let tree = Arborist::new(root)
            .load_inspection_tree(inspected, Some(project))
            .unwrap();
        let first = tree.inventory.get("node_modules/x").unwrap();
        assert_eq!(first.package["integrity"], "sha512-one");
        assert!(first.package.get("version").is_none());
        let target = tree.inventory.get("lib").unwrap();
        assert_eq!(target.package["version"], "3.0.0");
        assert!(target.package.get("integrity").is_none());
    }

    // npm 11.21.3 shrinkwrap.js #loadAll. The first file link owns the
    // target record, but both links contribute to the physical children.
    #[test]
    fn repeated_legacy_directory_links_project_each_child_in_order() {
        use crate::Shrinkwrap;
        use serde_json::json;
        use std::fs;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("lib")).unwrap();
        fs::write(root.join("lib/package.json"), r#"{"name":"lib"}"#).unwrap();
        let data = json!({
            "lockfileVersion":1,"requires":true,"dependencies":{
                "a":{"version":"file:lib","dependencies":{
                    "alias":{"version":"npm:first@1.0.0"},
                    "src":{"version":"owner/project#main"}
                }},
                "b":{"version":"file:lib","dependencies":{
                    "alias":{"version":"npm:second@1.0.0"},
                    "extra":{"version":"2.0.0"}
                }}
            }
        });
        let parsed = Shrinkwrap::from_json(data.clone()).unwrap();
        let alias = "lib/node_modules/alias";
        assert_eq!(parsed.packages[alias]["name"], "second");
        assert_eq!(
            parsed.packages["lib/node_modules/extra"]["version"],
            "2.0.0"
        );
        fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
        let inspected = Shrinkwrap::load_for_inspection(root).unwrap();
        assert_eq!(inspected.packages[alias]["version"], "npm:second@1.0.0");
        assert_eq!(
            inspected.packages["lib/node_modules/src"]["resolved"],
            "git+ssh://git@github.com/owner/project.git#main"
        );
        assert_eq!(
            inspected.packages["lib/node_modules/extra"]["version"],
            "2.0.0"
        );
    }

    // npm 11.21.3 shrinkwrap.js #metaFromLock checks spec.type, not
    // the file: prefix. A local tarball is still an archive, not a link.
    #[test]
    fn legacy_relative_directories_share_prefixed_link_validation() {
        use crate::Shrinkwrap;
        use serde_json::json;

        let read = |version: &str| {
            Shrinkwrap::from_json(json!({
                "lockfileVersion":1,"requires":true,
                "dependencies":{"pkg":{"version":version}}
            }))
        };
        for version in ["./pkg", "./pkg/", "./nested/child"] {
            let actual = read(version).unwrap();
            let expected = read(&format!("file:{version}")).unwrap();
            assert_eq!(actual.packages, expected.packages);
            assert_eq!(actual.packages["node_modules/pkg"]["link"], true);
        }
        for (path, version) in [("pkg.tgz", None), ("vendor/pkg-1.2.3.tgz", Some("1.2.3"))] {
            let archive = read(&format!("./{path}")).unwrap();
            let expected = read(&format!("file:{path}")).unwrap();
            assert_eq!(archive.packages, expected.packages);
            let pkg = &archive.packages["node_modules/pkg"];
            assert!(pkg.get("link").is_none());
            assert_eq!(pkg["resolved"], format!("file:{path}"));
            assert_eq!(pkg["version"].as_str(), version);
        }
        assert_eq!(read("./../pkg").unwrap_err().code, "EINVALIDLOCATION");
    }

    #[test]
    fn legacy_equal_depth_requests_compare_the_final_package_path() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;

        let url = "https://example.org/shared.tgz";
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"dependencies":{"left":"1","right":"1"}},
                "node_modules/left":{"version":"1.0.0","dependencies":{"z":"1"}},
                "node_modules/right":{"version":"1.0.0","dependencies":{"a":"1"}},
                "node_modules/left/node_modules/z":{
                    "version":"1.0.0","dependencies":{"shared":url}
                },
                "node_modules/right/node_modules/a":{
                    "version":"1.0.0","dependencies":{"shared":"^1"}
                },
                "node_modules/shared":{"version":"1.0.0","resolved":url}
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for version in [1, 2] {
            let data = tree.lockfile_with_version(Some(version)).unwrap();
            let shared = &data["dependencies"]["shared"];
            assert_eq!(shared["version"], "1.0.0");
            assert_eq!(shared["resolved"], url);
        }
    }

    // npm/cli 7acc3775 lib/node.js isRegistryDependency and shrinkwrap.js
    // metaFromNode vs #buildLegacyLockfile with omitLockfileRegistryResolved.
    #[test]
    fn mixed_incoming_specs_keep_only_the_modern_resolution() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;

        let url = "https://registry.example/x.tgz";
        for (spec, registry) in [
            ("1", true),
            ("2", true),
            ("https://registry.example/stale.tgz", false),
            ("file:other.tgz", false),
            (url, false),
        ] {
            for direct in [false, true] {
                let mut packages = json!({
                    "":{"name":"root","dependencies":{"a":"1"}},
                    "node_modules/a":{"version":"1.0.0","dependencies":{"x":spec}},
                    "node_modules/x":{"version":"1.0.0","resolved":url}
                });
                if direct {
                    packages[""]["dependencies"]["x"] = "1".into();
                }
                let lock = Shrinkwrap::from_json(json!({"lockfileVersion":2,"packages":packages}));
                let tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
                let data = tree.lockfile_for_install(Some(2), true).unwrap();
                let modern = &data["packages"]["node_modules/x"];
                assert_eq!(modern["resolved"].as_str(), (!registry).then_some(url));
                let legacy = &data["dependencies"]["x"];
                let version = if direct || spec == "1" { "1.0.0" } else { url };
                assert_eq!(legacy["version"], version);
                assert!(legacy.get("resolved").is_none());
            }
        }
    }

    // npm/cli 7acc3775 lib/shrinkwrap.js #buildLegacyLockfile
    // checks rSpec and spec independently. Keep the local pin only in
    // packages when a satisfied registry range supplies the request.
    #[test]
    fn legacy_registry_range_does_not_publish_a_local_resolution() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;

        for source in ["file:vendor/demo.tgz", "file:vendor/demo"] {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":{"name":"root","dependencies":{"demo":"1"}},
                    "node_modules/demo":{"version":"1.2.3","resolved":source}
                }
            }))
            .unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            assert!(tree.edge_valid(&tree.root().unwrap().edges_out["demo"]));
            for version in [1, 2] {
                let data = tree.lockfile_with_version(Some(version)).unwrap();
                let legacy = &data["dependencies"]["demo"];
                assert_eq!(legacy["version"], "1.2.3");
                assert!(legacy.get("resolved").is_none());
                if version == 2 {
                    assert_eq!(data["packages"]["node_modules/demo"]["resolved"], source);
                }
            }
        }
    }

    // npm/cli 7acc3775 Node.version and #buildLegacyLockfile.
    // An alias and the modern package record must use the same version.
    #[test]
    fn legacy_alias_uses_current_package_version() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;

        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"dependencies":{"alias":"npm:real@*"}},
                "node_modules/alias":{"name":"real","version":"1.0.0"}
            }
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let slot = "node_modules/alias";
        tree.inventory.nodes[slot].package["version"] = json!("2.0.0");
        for version in [1, 2] {
            let data = tree.lockfile_with_version(Some(version)).unwrap();
            assert_eq!(data["dependencies"]["alias"]["version"], "npm:real@2.0.0");
            if version == 2 {
                assert_eq!(data["packages"][slot]["version"], "2.0.0");
            }
        }

        // npm 11.21.3 #buildLegacyLockfile uses Node.version, whose
        // fallback is the empty string. Keep the trailing alias separator.
        let package = &mut tree.inventory.nodes[slot].package;
        package.as_object_mut().unwrap().shift_remove("version");
        for version in [1, 2] {
            let data = tree.lockfile_with_version(Some(version)).unwrap();
            assert_eq!(data["dependencies"]["alias"]["version"], "npm:real@");
            if version == 2 {
                assert_eq!(data["packages"][slot], json!({"name":"real"}));
            }
        }
    }

    // npm/cli 7acc3775 lib/shrinkwrap.js #buildLegacyLockfile.
    // npm 11.21.3 loadVirtual + commit uses JS string interpolation for
    // aliases and preserves even empty containers as non-alias versions.
    #[test]
    fn legacy_versions_use_the_live_json_fields() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let arb = Arborist::new(tmp.path());
        for (name, value, expected) in [
            (json!("real"), json!(1), json!("npm:real@1")),
            (json!("real"), json!(true), json!("npm:real@true")),
            (json!("real"), json!(false), json!("npm:real@")),
            (json!("real"), json!(null), json!("npm:real@")),
            (json!("r"), json!({}), json!("npm:r@[object Object]")),
            (json!("r"), json!([1, null, 2]), json!("npm:r@1,,2")),
            (json!(["alias"]), json!(1), json!("npm:alias@1")),
            (json!(true), json!("1.0.0"), json!("npm:true@1.0.0")),
            (json!(null), json!("1.0.0"), json!("1.0.0")),
            (json!("alias"), json!([]), json!([])),
            (json!("alias"), json!({}), json!({})),
        ] {
            let data = json!({"lockfileVersion":2,"requires":true,"packages":{
                "":{"name":"root","dependencies":{"alias":"*"}},
                "node_modules/alias":{"name":name,"version":value}
            }});
            let tree = arb
                .load_inspection_tree(Shrinkwrap::from_json(data).unwrap(), None)
                .unwrap();
            for version in [1, 2] {
                let output = tree.lockfile_with_version(Some(version)).unwrap();
                assert_eq!(output["dependencies"]["alias"]["version"], expected);
            }
        }
    }

    // npm 11.21.3 loadVirtual on a v1 lock, lib/shrinkwrap.js #metaFromLock.
    // With integrity, a bare alias projects the target and wildcard range.
    // Without integrity, inspection keeps the original registry request.
    #[test]
    fn bare_legacy_aliases_distinguish_scope_and_version_separators() {
        use crate::Shrinkwrap;
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for target in ["real", "@scope/real"] {
            for suffix in ["", "@", "@*"] {
                let raw = format!("npm:{target}{suffix}");
                let mut data = json!({
                    "lockfileVersion":1,"requires":true,
                    "dependencies":{"alias":{"version":raw}}
                });
                let slot = "node_modules/alias";
                let file = root.join("package-lock.json");
                std::fs::write(&file, data.to_string()).unwrap();
                let plain = Shrinkwrap::load_for_inspection(root).unwrap();
                assert_eq!(plain.packages[slot]["version"], raw);
                assert!(plain.packages[slot].get("name").is_none());

                data["dependencies"]["alias"]["integrity"] = json!("sha512-AA==");
                std::fs::write(&file, data.to_string()).unwrap();
                let inspected = Shrinkwrap::load_for_inspection(root).unwrap();
                assert_eq!(inspected.packages[slot]["name"], target);
                assert_eq!(inspected.packages[slot]["version"], "*");
            }
        }
    }

    // npm 11.21.3 loadVirtual on a v1 lock with nested dependencies.
    // Coercion must happen before a child's requires type is selected.
    #[test]
    fn inspected_legacy_flags_classify_requests_before_projection() {
        use crate::Shrinkwrap;
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("package-lock.json");
        for (flag, raw, field) in [
            ("dev", json!("false"), "devDependencies"),
            ("dev", json!([]), "devDependencies"),
            ("optional", json!(1), "optionalDependencies"),
            ("optional", json!(0), "dependencies"),
            ("bundled", json!({}), "dependencies"),
        ] {
            let data = json!({
                "lockfileVersion":1,"requires":true,
                "dependencies":{"parent":{
                    "version":"1.0.0","requires":{"child":"1"},
                    "dependencies":{"child":{"version":"1.0.0",(flag):raw}}
                }}
            });
            std::fs::write(&file, data.to_string()).unwrap();
            let lock = Shrinkwrap::load_for_inspection(tmp.path()).unwrap();
            let parent = &lock.packages["node_modules/parent"];
            let child = &lock.packages["node_modules/parent/node_modules/child"];
            assert_eq!(parent[field]["child"], "1", "{flag}={raw}");
            if flag == "bundled" {
                assert_eq!(parent["bundleDependencies"], json!(["child"]));
                assert_eq!(child["inBundle"], true);
            } else if field == "dependencies" {
                assert!(child.get(flag).is_none());
            } else {
                assert_eq!(child[flag], true);
            }
        }
    }

    // npm 11.21.3 #loadAll and #fixDependencies apply Object.entries
    // to v1 dependency tables and enumerate numeric requires keys.
    #[test]
    fn legacy_inspection_enumerates_numeric_entries_and_requests() {
        use crate::Shrinkwrap;
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("package-lock.json");
        let children = json!([{"version":"1.0.0","optional":true},{"version":"2.0.0"}]);
        for nested in [false, true] {
            let mut data = json!({"lockfileVersion":1,"requires":true,"dependencies":children});
            let base = if nested {
                data["dependencies"] = json!({"parent":{
                    "version":"1.0.0","requires":["1","2"],"dependencies":children
                }});
                "node_modules/parent/node_modules"
            } else {
                "node_modules"
            };
            std::fs::write(&file, data.to_string()).unwrap();
            let lock = Shrinkwrap::load_for_inspection(tmp.path()).unwrap();
            assert_eq!(lock.packages[&format!("{base}/0")]["optional"], true);
            assert_eq!(lock.packages[&format!("{base}/1")]["version"], "2.0.0");
            if nested {
                let parent = &lock.packages["node_modules/parent"];
                assert_eq!(parent["optionalDependencies"], json!({"0":"1"}));
                assert_eq!(parent["dependencies"], json!({"1":"2"}));
            }
        }
    }

    // npm/cli 7acc3775 shrinkwrap.js #metaFromLock calls consistentResolve.
    // This revision preserves explicit HTTPS. npm 11.21.3 chooses SSH for
    // the same unauthenticated HTTPS request, but agrees on shortcuts.
    #[test]
    fn inspected_legacy_git_shortcuts_use_the_parsed_resolution() {
        use crate::Shrinkwrap;
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("package-lock.json");
        let ssh = "git+ssh://git@github.com/owner/project.git#main";
        let https = "git+https://github.com/owner/project.git#main";
        let other = "git+https://example.com/owner/project.git#main";
        for (raw, resolved) in [
            ("owner/project#main", ssh),
            ("github:owner/project#main", ssh),
            ("git://github.com/owner/project#main", ssh),
            ("git+ssh://git@github.com/owner/project#main", ssh),
            ("git+https://github.com/owner/project#main", https),
            (other, other),
        ] {
            let data = json!({
                "lockfileVersion":1,"requires":true,
                "dependencies":{"pkg":{"version":raw}}
            });
            std::fs::write(&file, data.to_string()).unwrap();
            let lock = Shrinkwrap::load_for_inspection(tmp.path()).unwrap();
            let pkg = &lock.packages["node_modules/pkg"];
            assert_eq!(pkg["resolved"], resolved, "{raw}");
            assert!(pkg.get("version").is_none(), "{raw}");
        }
    }

    // npm/cli 7acc3775 lib/shrinkwrap.js #metaFromLock, exercised
    // with npm 11.21.3 loadVirtual. Only an unverified Git version
    // returns early, before copying the bundled flag.
    #[test]
    fn inspected_git_pins_distinguish_integrity_and_shortcuts() {
        use crate::Shrinkwrap;
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("package-lock.json");
        let url = "git+https://example.com/owner/project.git#main";
        let data = json!({
            "lockfileVersion":1,"requires":true,
            "dependencies":{
                "early":{"version":url,"bundled":true},
                "full":{"version":url,"integrity":"sha512-fake","bundled":true},
                "short":{"version":"owner/project#main","integrity":"sha512-fake","bundled":true}
            }
        });
        std::fs::write(&file, data.to_string()).unwrap();
        let lock = Shrinkwrap::load_for_inspection(tmp.path()).unwrap();
        let early = &lock.packages["node_modules/early"];
        assert_eq!(early["resolved"], url);
        assert!(early.get("inBundle").is_none());
        let full = &lock.packages["node_modules/full"];
        assert_eq!(full["resolved"], "https://example.com/owner/project.git");
        let short = &lock.packages["node_modules/short"];
        assert!(short.get("resolved").is_none());
        for pkg in [full, short] {
            assert_eq!(pkg["integrity"], "sha512-fake");
            assert_eq!(pkg["inBundle"], true);
            assert!(pkg.get("version").is_none());
        }
    }

    // npm/cli 7acc3775 #metaFromLock and #fixDependencies. Checked
    // with npm 11.21.3 loadVirtual, including table-only newer headers.
    #[test]
    fn inspected_legacy_requests_ignore_stale_modern_dependency_fields() {
        use crate::Shrinkwrap;
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("package-lock.json");
        for version in [1, 2] {
            let data = json!({
                "lockfileVersion":version,"requires":true,
                "dependencies":{
                    "a":{
                        "version":"1.0.0","requires":{"b":"1","c":"1"},
                        "optionalDependencies":{"ghost":"2"},
                        "devDependencies":{"ghost":"3"},
                        "bundleDependencies":["ghost"],"inBundle":true
                    },
                    "b":{"version":"1.0.0"},
                    "c":{"version":"1.0.0","optional":true}
                }
            });
            std::fs::write(&file, data.to_string()).unwrap();
            let lock = Shrinkwrap::load_for_inspection(tmp.path()).unwrap();
            let pkg = &lock.packages["node_modules/a"];
            assert_eq!(pkg["dependencies"], json!({"b":"1"}));
            assert_eq!(pkg["optionalDependencies"], json!({"c":"1"}));
            for key in ["devDependencies", "bundleDependencies", "inBundle"] {
                assert!(pkg.get(key).is_none(), "{version}: {key}");
            }
        }
    }

    // npm 11.21.3 #fixDependencies and #resolveMetaNode on two nested
    // directory links. The closer physical provider wins over a root pin.
    #[test]
    fn legacy_requests_follow_directory_ancestors_between_link_targets() {
        use crate::Shrinkwrap;
        use serde_json::json;

        for (flag, field) in [
            ("dev", "devDependencies"),
            ("optional", "optionalDependencies"),
        ] {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":1,"requires":true,
                "dependencies":{
                    "child":{"version":"2.0.0"},
                    "outer":{
                        "version":"file:packages/outer","requires":{"child":"1"},
                        "dependencies":{"child":{"version":"1.0.0",(flag):true}}
                    },
                    "inner":{
                        "version":"file:packages/outer/inner","requires":{"plugin":"1"},
                        "dependencies":{"plugin":{"version":"1.0.0","requires":{"child":"1"}}}
                    }
                }
            }))
            .unwrap();
            let plugin = &lock.packages["packages/outer/inner/node_modules/plugin"];
            assert_eq!(plugin[field]["child"], "1");
            assert!(plugin.get("dependencies").is_none());
            assert_eq!(lock.packages["node_modules/child"]["version"], "2.0.0");
        }
    }

    #[test]
    fn legacy_relative_requests_keep_parent_components() {
        assert_eq!(super::legacy_spec("file:.././kit//."), "file:../kit");
        assert_eq!(super::legacy_spec("file:././a//b/"), "file:a/b");
        assert_eq!(super::legacy_spec(".././kit"), ".././kit");
    }

    // npm/cli 7acc3775 shrinkwrap.js #buildLegacyLockfile. npm 11.21.3
    // loadVirtual + commit resolves nested ".." in requires while leaving
    // the modern manifest requests and their leading parents intact.
    #[test]
    fn legacy_requires_resolve_parent_segments_without_changing_the_manifest() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;

        let deps = json!({
            "self":"file:./tmp/..","first":"file:vendor/../leaf",
            "second":"file:../vendor/../../leaf","third":"file:.././kit//.",
            "last":"file:../a/./../b.tgz"
        });
        let data = json!({
            "lockfileVersion":2,"requires":true,"packages":{
                "":{"name":"root","version":"1.0.0","dependencies":{"a":"1"}},
                "node_modules/a":{"version":"1.0.0","dependencies":deps}
            }
        });
        let lock = Shrinkwrap::from_json(data).unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for version in [1, 2] {
            let output = tree.lockfile_with_version(Some(version)).unwrap();
            assert_eq!(
                output["dependencies"]["a"]["requires"],
                json!({
                    "self":"file:","first":"file:leaf","second":"file:../../leaf",
                    "third":"file:../kit","last":"file:../b.tgz"
                })
            );
            if version == 2 {
                assert_eq!(output["packages"]["node_modules/a"]["dependencies"], deps);
            }
        }
    }

    // npm/cli 7acc3775 shrinkwrap.js #buildLegacyLockfile and relpath.js.
    #[test]
    fn workspace_self_request_uses_an_empty_legacy_relative_path() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;

        for spec in ["file:.", "file:./", "file:./.", "file:.//."] {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,
                "packages":{
                    "":{"name":"proj","workspaces":["ws/*"]},
                    "node_modules/kit":{"link":true,"resolved":"ws/kit"},
                    "ws/kit":{"name":"kit","version":"1.0.0","dependencies":{"kit":spec}}
                }
            }))
            .unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            for version in [1, 2] {
                let data = tree.lockfile_with_version(Some(version)).unwrap();
                assert_eq!(data["dependencies"]["kit"]["requires"]["kit"], "file:");
                if version == 2 {
                    assert_eq!(data["packages"]["ws/kit"]["dependencies"]["kit"], spec);
                }
            }
        }
    }

    // A link under two nested packages points to a much shallower target.
    // The leaf must be emitted under both logical paths, with the back-link
    // skipped only while its target is already an ancestor.
    #[test]
    fn nested_links_follow_logical_children() {
        use crate::{Flags, Inventory, Node, Shrinkwrap, Tree};
        use serde_json::json;

        let outer = "node_modules/outer";
        let middle = "node_modules/outer/node_modules/middle";
        let nested = "node_modules/outer/node_modules/middle/node_modules/shared";
        let leaf = "../shared/node_modules/leaf";
        let mut inventory = Inventory::default();
        for location in ["", outer, middle, leaf] {
            inventory.add(Node::new(location, json!({"version":"1.0.0"})).unwrap());
        }
        let pkg = json!({"version":"2.0.0","dependencies":{"leaf":"1"}});
        inventory.add(Node::new("../shared", pkg).unwrap());
        for location in [
            "node_modules/shared",
            nested,
            "../shared/node_modules/leaf/node_modules/shared",
        ] {
            let mut link = Node::new(location, json!({})).unwrap();
            link.target = Some("../shared".into());
            inventory.add(link);
        }
        let tree = Tree::from_inventory(inventory, false);
        let mut packages = json!({});
        for (path, node) in tree.inventory.iter() {
            packages[path] = Shrinkwrap::meta_from_node(node, Flags::default()).unwrap();
        }
        let deps = tree.actual_legacy_dependencies(&packages, None).unwrap();
        let shared = json!({
            "version": "file:../shared",
            "requires": {"leaf":"1"},
            "dependencies": {"leaf":{"version":"1.0.0"}}
        });
        assert_eq!(deps["shared"], shared);
        let inner = &deps["outer"]["dependencies"]["middle"]["dependencies"];
        assert_eq!(inner["shared"], shared);
        assert_eq!(deps.len(), 2);
    }

    // npm/cli 7acc3775 #buildLegacyLockfile walks only target.children.
    // npm 11.21.3 loadVirtual preserves a disconnected physical entry
    // in packages but never fabricates a missing parent in dependencies.
    #[test]
    fn inspected_legacy_tree_skips_disconnected_physical_children() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let orphan = "node_modules/missing/node_modules/extra";
        let data = json!({"lockfileVersion":3,"requires":true,"packages":{
            "":{"name":"root","dependencies":{"a":"1"}},
            "node_modules/a":{"version":"1.0.0"},
            (orphan):{"version":"1.0.0"}
        }});
        let tree = Arborist::new(tmp.path())
            .load_inspection_tree(Shrinkwrap::from_json(data).unwrap(), None)
            .unwrap();
        for version in [1, 2] {
            let lock = tree.lockfile_with_version(Some(version)).unwrap();
            assert_eq!(lock["dependencies"], json!({"a":{"version":"1.0.0"}}));
            if version == 2 {
                assert_eq!(lock["packages"][orphan], json!({"version":"1.0.0"}));
            }
            let error = tree.lockfile_for_install(Some(version), false).unwrap_err();
            assert_eq!(error.code, "EINVALIDLOCK");
        }
    }

    // npm/cli 7acc3775 lib/shrinkwrap.js #buildLegacyLockfile.
    // npm 11.21.3 commit() expands the physical child under both aliases.
    #[test]
    fn legacy_installs_repeat_shared_link_children_without_losing_validation() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;

        let mut packages = json!({
            "":{"name":"root","dependencies":{"a":"file:lib","b":"file:lib"}},
            "lib":{"name":"lib","version":"1.0.0","dependencies":{"leaf":"1"}},
            "node_modules/a":{"link":true,"resolved":"lib"},
            "node_modules/b":{"link":true,"resolved":"lib"},
            "lib/node_modules/leaf":{"version":"1.0.0"}
        });
        let build = |packages| {
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
            Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap()
        };
        let tree = build(packages.clone());
        for version in [1, 2] {
            let lock = tree.lockfile_with_version(Some(version)).unwrap();
            let deps = &lock["dependencies"];
            assert_eq!(deps["a"], deps["b"]);
            assert_eq!(deps["a"]["version"], "file:lib");
            assert_eq!(deps["b"]["dependencies"]["leaf"]["version"], "1.0.0");
        }
        packages["node_modules/missing/node_modules/extra"] = json!({"version":"1.0.0"});
        let tree = build(packages);
        let error = tree.lockfile_with_version(Some(2)).unwrap_err();
        assert_eq!(error.code, "EINVALIDLOCK");
    }

    // npm/cli 7acc3775 lib/shrinkwrap.js #buildLegacyLockfile walks
    // node.target.children, even for a physically shallower target.
    #[test]
    fn nested_legacy_alias_expands_a_shallower_target() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;

        let link = "node_modules/outer/node_modules/middle/node_modules/shared";
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"name":"root","dependencies":{"outer":"1"}},
                "node_modules/outer":{"version":"1.0.0","dependencies":{"middle":"1"}},
                "node_modules/outer/node_modules/middle":{
                    "version":"1.0.0","dependencies":{"shared":"file:../../../../lib"}
                },
                (link):{"link":true,"resolved":"lib"},
                "lib":{"name":"lib","version":"1.0.0","dependencies":{"leaf":"1"}},
                "lib/node_modules/leaf":{"version":"1.0.0"}
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for version in [1, 2] {
            let lock = tree.lockfile_with_version(Some(version)).unwrap();
            let middle = &lock["dependencies"]["outer"]["dependencies"]["middle"];
            let shared = &middle["dependencies"]["shared"];
            assert_eq!(shared["version"], "file:lib");
            assert_eq!(shared["requires"]["leaf"], "1");
            assert_eq!(shared["dependencies"]["leaf"]["version"], "1.0.0");
        }
    }

    // npm/cli 7acc3775 lib/shrinkwrap.js #buildLegacyLockfile. A slot
    // can be both a normal installed dependency and a link's target.
    #[test]
    fn legacy_alias_and_installed_target_both_include_nested_dependencies() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;

        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"name":"root","dependencies":{"a":"file:node_modules/b","b":"1"}},
                "node_modules/b":{"version":"1.0.0","dependencies":{"leaf":"1"}},
                "node_modules/a":{"link":true,"resolved":"node_modules/b"},
                "node_modules/b/node_modules/leaf":{"version":"1.0.0"}
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for version in [1, 2] {
            let lock = tree.lockfile_with_version(Some(version)).unwrap();
            let deps = &lock["dependencies"];
            assert_eq!(deps["a"]["version"], "file:node_modules/b");
            assert_eq!(deps["b"]["version"], "1.0.0");
            for name in ["a", "b"] {
                assert_eq!(deps[name]["requires"]["leaf"], "1");
                assert_eq!(deps[name]["dependencies"]["leaf"]["version"], "1.0.0");
            }
        }
    }

    // npm/cli 7acc3775 lib/arborist/load-virtual.js #loadLink and
    // lib/shrinkwrap.js #buildLegacyLockfile. The compatibility table,
    // unlike the link's packages row, reports an extraneous link.
    #[test]
    fn legacy_links_keep_only_the_extraneous_flag() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;

        for declared in [false, true] {
            let mut root = json!({"name":"root"});
            if declared {
                root["devDependencies"] = json!({"a":"file:lib"});
            }
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":root,
                    "lib":{"name":"lib","version":"1.0.0","extraneous":!declared},
                    "node_modules/a":{"link":true,"resolved":"lib"}
                }
            }))
            .unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let data = tree.lockfile_with_version(Some(2)).unwrap();
            let alias = &data["dependencies"]["a"];
            assert_eq!(alias["version"], "file:lib");
            assert_eq!(alias.get("extraneous").is_some(), !declared);
            assert!(alias.get("dev").is_none());
            let row = &data["packages"]["node_modules/a"];
            assert_eq!(row, &json!({"link":true,"resolved":"lib"}));
        }
    }

    // npm/cli 7acc3775 calc-dep-flags.js link propagation and
    // shrinkwrap.js #buildLegacyLockfile. Dropping one alias does not
    // make its target or another alias to that target extraneous.
    #[test]
    fn legacy_links_use_individual_flags_after_root_edits() {
        use crate::{Arborist, Shrinkwrap};
        use serde_json::json;

        for removed in ["a", "b"] {
            let kept = if removed == "a" { "b" } else { "a" };
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":{"name":"root","dependencies":{"a":"file:lib","b":"file:lib"}},
                    "lib":{"name":"lib","version":"1.0.0"},
                    "node_modules/a":{"link":true,"resolved":"lib"},
                    "node_modules/b":{"link":true,"resolved":"lib"}
                }
            }))
            .unwrap();
            let live = json!({"name":"root","dependencies":{(kept):"file:lib"}});
            let tree = Arborist::load_from_shrinkwrap(lock, Some(live)).unwrap();
            for version in [1, 2] {
                let lock = tree.lockfile_with_version(Some(version)).unwrap();
                let deps = &lock["dependencies"];
                assert_eq!(
                    deps[removed],
                    json!({"version":"file:lib","extraneous":true})
                );
                assert_eq!(deps[kept], json!({"version":"file:lib"}));
                if version == 2 {
                    let table = &lock["packages"];
                    assert!(table["lib"].get("extraneous").is_none());
                    for link in ["node_modules/a", "node_modules/b"] {
                        assert_eq!(table[link], json!({"link":true,"resolved":"lib"}));
                    }
                }
            }
        }
    }

    #[test]
    fn absent_external_target_cannot_supply_a_legacy_entry() {
        use crate::{Inventory, Node, Tree};
        use serde_json::json;

        let mut inventory = Inventory::default();
        inventory.add(Node::new("", json!({"name":"root"})).unwrap());
        let mut link = Node::new("node_modules/a", json!({})).unwrap();
        link.target = Some("../missing".into());
        inventory.add(link);
        let tree = Tree::from_inventory(inventory, false);
        let packages = json!({"node_modules/a":{"link":true,"resolved":"../missing"}});
        let error = tree.actual_legacy_dependencies(&packages, None).unwrap_err();
        assert_eq!(error.code, "EINVALIDLOCK");
        assert_eq!(error.message, "../missing");
    }

    // npm/cli workspaces/arborist/test/version-from-tgz.js.
    #[test]
    fn local_tarball_basenames() {
        for path in ["asdf-foo-1.2.3.tgz", "/path/to/asdf-foo-1.2.3.tgz"] {
            assert_eq!(
                archive_version("asdf-foo", path),
                Some(("asdf-foo".to_owned(), "1.2.3"))
            );
        }
        for path in ["/path/to/x.tgz", "/path/to/x-a3wasf.tgz"] {
            assert_eq!(archive_version("x", path), None);
        }
    }

    // Extend npm/cli 7acc3775 workspaces/arborist/test/version-from-tgz.js.
    #[test]
    fn inferred_tarball_versions_use_semver_version() {
        for (slot, source) in [
            ("foo", "file:foo-v1.2.3-rc.1+build.7.tgz"),
            ("foo", "https://x.y/path/foo-v1.2.3-rc.1+build.7.tgz"),
            ("alias", "https://x.y/foo/-/foo-v1.2.3-rc.1+build.7.tgz"),
        ] {
            assert_eq!(
                archive_version(slot, source),
                Some(("foo".to_owned(), "1.2.3-rc.1")),
                "{source}"
            );
        }
        assert_eq!(
            archive_version("foo", "file:foo-1.2.3+bad..build.tgz"),
            None
        );
    }

    #[test]
    fn scoped_tarball_with_matching_slot() {
        for url in [
            "https://x.y/p/a/t/h/@asdf%2Ffoo/-/foo-1.2.3.tgz",
            "https://x.y/p/a/t/h/@asdf/foo/-/foo-1.2.3.tgz",
        ] {
            assert_eq!(
                archive_version("@asdf/foo", url),
                Some(("@asdf/foo".to_owned(), "1.2.3"))
            );
        }
    }

    // npm/cli 7acc3775 lib/shrinkwrap.js #metaFromLock. A range/tag
    // survives only through the no-integrity registry fallback. It cannot
    // supply an exact version when integrity is present.
    #[test]
    fn legacy_inspection_does_not_infer_versions_from_registry_ranges_or_tags() {
        use crate::Shrinkwrap;
        use serde_json::json;
        use std::fs;

        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("package-lock.json");
        for integrity in [false, true] {
            for request in ["latest", "^1.2.3", ""] {
                let mut entry = json!({
                    "version":request,"requires":{"leaf":"1"},
                    "devOptional":true,"peer":true,"extraneous":true
                });
                if integrity {
                    entry["integrity"] = "sha512-testing".into();
                }
                let input = json!({
                    "lockfileVersion":1,"requires":true,
                    "dependencies":{"host":entry,"leaf":{"version":"1.0.0"}}
                });
                fs::write(&path, input.to_string()).unwrap();
                let lock = Shrinkwrap::load_for_inspection(tmp.path()).unwrap();
                let host = &lock.packages["node_modules/host"];
                let expected = (!integrity && !request.is_empty()).then_some(request);
                assert_eq!(host["version"].as_str(), expected);
                assert_eq!(host["integrity"].is_string(), integrity);
                assert_eq!(host["dependencies"]["leaf"], "1");
                for field in ["devOptional", "peer", "extraneous"] {
                    assert!(host.get(field).is_none());
                }
                assert_eq!(fs::read_to_string(&path).unwrap(), input.to_string());
            }
        }
    }

    // npm/cli 7acc3775 test/spec-from-lock.js invalid request fixture
    // through lib/shrinkwrap.js #metaFromLock.
    #[test]
    fn invalid_legacy_request_keeps_graph_metadata_without_a_source() {
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let input = json!({
            "lockfileVersion":1,"requires":true,"dependencies":{
                "host":{
                    "version":"url:// not even close to a ! valid @ npm @ specifier",
                    "resolved":"https://example.invalid/host/-/host-1.2.3.tgz",
                    "dev":true,"optional":true,"peer":true,"extraneous":true,
                    "requires":{"leaf":"1"}
                },
                "leaf":{"version":"1.0.0"}
            }
        });
        std::fs::write(root.join("package-lock.json"), input.to_string()).unwrap();
        let inspected = crate::Shrinkwrap::load_for_inspection(root).unwrap();
        assert_eq!(
            inspected.packages["node_modules/host"],
            json!({"dev":true,"optional":true,"dependencies":{"leaf":"1"}})
        );
    }

    #[test]
    fn inspection_inference_does_not_mutate_install_pins() {
        use serde_json::json;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let input = json!({"lockfileVersion":1,"requires":true,"dependencies":{
            "alias":{"version":"npm:target@1.0.0","resolved":"https://example.invalid/target/-/target-1.1.0.tgz"},
            "pinned":{"from":"^1","version":"1.0.0","resolved":"https://example.invalid/pinned/-/pinned-1.1.0.tgz"},
            "opaque":{"version":"1.0.0","resolved":"https://example.invalid/archive.tgz"},
            "built":{"version":"1.0.0","resolved":"https://example.invalid/built/-/built-v1.2.3+ci.7.tgz"},
            "@scope/abc":{"version":"1.0.0","resolved":"https://example.invalid/@scope/abc/-/abc-1.2.3.tgz"}
        }});
        let path = root.join("package-lock.json");
        std::fs::write(&path, input.to_string()).unwrap();
        let displayed = crate::Shrinkwrap::load_for_inspection(root)
            .unwrap()
            .packages;
        assert_eq!(displayed["node_modules/alias"]["version"], "1.1.0");
        assert_eq!(displayed["node_modules/alias"]["name"], "target");
        assert_eq!(displayed["node_modules/pinned"]["version"], "1.0.0");
        assert_eq!(displayed["node_modules/built"]["version"], "1.2.3");
        assert_eq!(displayed["node_modules/@scope/abc"]["version"], "1.2.3");
        assert!(displayed["node_modules/opaque"].get("version").is_none());
        let actual = crate::Shrinkwrap::load(root).unwrap();
        for name in ["alias", "pinned", "opaque", "built", "@scope/abc"] {
            assert_eq!(
                actual.packages[&format!("node_modules/{name}")]["version"],
                "1.0.0"
            );
        }
        assert_eq!(std::fs::read_to_string(path).unwrap(), input.to_string());
    }

    // npm/cli 7acc3775 lib/arborist/load-virtual.js #assignBundles
    // checks the original header even when only a legacy table exists.
    #[test]
    fn inspection_only_infers_bundle_roots_for_original_legacy_headers() {
        use crate::Shrinkwrap;
        use serde_json::json;
        use std::fs;

        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("package-lock.json");
        for version in 1..=4 {
            let input = json!({
                "lockfileVersion":version,"requires":true,
                "dependencies":{"host":{
                    "version":"1.0.0","requires":{"child":"1"},
                    "dependencies":{"child":{"version":"1.0.0","bundled":true}}
                }}
            });
            fs::write(&path, input.to_string()).unwrap();
            let lock = Shrinkwrap::load_for_inspection(tmp.path()).unwrap();
            let host = &lock.packages["node_modules/host"];
            let child = &lock.packages["node_modules/host/node_modules/child"];
            assert_eq!(host["dependencies"]["child"], "1");
            assert_eq!(host["bundleDependencies"].is_array(), version == 1);
            assert_eq!(child["inBundle"], true);
            assert_eq!(fs::read_to_string(&path).unwrap(), input.to_string());
        }
    }

    // npm/cli@7acc3775 test/shrinkwrap.js "errors on a lockfileVersion
    // newer than supported" and load-virtual.js #assignBundles. The original
    // header is compared numerically before legacy migration changes it.
    #[test]
    fn inspection_accepts_decimal_header_spellings_without_relaxing_installs() {
        use crate::Shrinkwrap;
        use serde_json::json;
        use std::fs;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let path = root.join("package-lock.json");
        for (header, expected) in [
            (json!("1"), 1),
            (json!("2.0"), 2),
            (json!(" 03 "), 3),
            (json!("\u{feff}3"), 3),
            (json!("4e0"), 4),
            (json!(3.0), 3),
        ] {
            for legacy in [false, true] {
                let mut doc = json!({"lockfileVersion":header});
                if legacy {
                    doc["dependencies"] = json!({"a":{"version":"1.0.0"}});
                } else {
                    doc["packages"] = json!({"node_modules/a":{"version":"1.0.0"}});
                }
                fs::write(&path, doc.to_string()).unwrap();
                let lock = Shrinkwrap::load_for_inspection(root).unwrap();
                assert_eq!(lock.ancient, expected == 1);
                assert_eq!(lock.packages["node_modules/a"]["version"], "1.0.0");
                if !legacy {
                    assert_eq!(lock.version, expected);
                }
                let err = Shrinkwrap::load(root).unwrap_err();
                assert_eq!(err.code, "ELOCKFILEVERSION");
                assert_eq!(fs::read_to_string(&path).unwrap(), doc.to_string());
            }
        }
        for header in [json!("5"), json!("1e1"), json!(4.5)] {
            let doc = json!({"lockfileVersion":header,"dependencies":{}});
            fs::write(&path, doc.to_string()).unwrap();
            let error = Shrinkwrap::load_for_inspection(root).unwrap_err();
            assert_eq!(error.code, "ELOCKFILEVERSION");
            assert!(error.to_string().contains("only supports up to 4"));
        }
    }

    // npm/cli@7acc3775 Shrinkwrap.load keeps originalLockfileVersion
    // separately from its chosen output version and the v1 migration.
    #[test]
    fn inspection_keeps_falsy_original_headers_distinct_from_the_default_version() {
        use crate::Shrinkwrap;
        use serde_json::json;
        use std::fs;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let path = root.join("package-lock.json");
        for header in [json!(null), json!(false), json!(0), json!("")] {
            for legacy in [false, true] {
                let mut doc = json!({"lockfileVersion":header});
                if legacy {
                    doc["dependencies"] = json!({"a":{"version":"1.0.0"}});
                } else {
                    doc["packages"] = json!({"node_modules/a":{"version":"1.0.0"}});
                }
                fs::write(&path, doc.to_string()).unwrap();
                let lock = Shrinkwrap::load_for_inspection(root).unwrap();
                assert!(lock.ancient);
                assert_eq!(lock.version, if legacy { 1 } else { 3 });
                assert_eq!(lock.packages["node_modules/a"]["version"], "1.0.0");
                assert_eq!(Shrinkwrap::load(root).unwrap_err().code, "ELOCKFILEVERSION");
                assert_eq!(fs::read_to_string(&path).unwrap(), doc.to_string());
            }
        }
    }

    #[test]
    fn inspection_inference_uses_table_shape_without_relaxing_installer_validation() {
        use crate::Shrinkwrap;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let path = root.join("package-lock.json");
        let mut document = serde_json::json!({"dependencies":{"a":{"version":"1.0.0"}}});
        for v in [2, 3, 4] {
            document["lockfileVersion"] = v.into();
            std::fs::write(&path, document.to_string()).unwrap();
            assert_eq!(Shrinkwrap::load(root).unwrap_err().code, "EINVALIDLOCK");
            let inspected = Shrinkwrap::load_for_inspection(root).unwrap();
            assert_eq!(inspected.packages["node_modules/a"]["version"], "1.0.0");
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                document.to_string()
            );
        }
        document["lockfileVersion"] = 5.into();
        std::fs::write(&path, document.to_string()).unwrap();
        assert_eq!(
            Shrinkwrap::load_for_inspection(root).unwrap_err().code,
            "ELOCKFILEVERSION"
        );

        document["lockfileVersion"] = 1.into();
        document["packages"] = serde_json::json!({"node_modules/a":{"version":"2.0.0"}});
        std::fs::write(&path, document.to_string()).unwrap();
        assert_eq!(
            Shrinkwrap::load_for_inspection(root).unwrap().packages["node_modules/a"]["version"],
            "2.0.0"
        );
    }

    // npm/cli@7acc3775 Shrinkwrap.load tests data.dependencies && !data.packages.
    // A present empty table still takes precedence over legacy declarations.
    #[test]
    fn inspection_distinguishes_falsy_package_tables_from_empty_ones() {
        use crate::Shrinkwrap;
        use serde_json::json;
        use std::fs;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let path = root.join("package-lock.json");
        for (table, legacy) in [
            (json!(false), true),
            (json!(0), true),
            (json!(""), true),
            (json!({}), false),
            (json!([]), false),
        ] {
            let data = json!({
                "lockfileVersion":3,"requires":true,"packages":table,
                "dependencies":{"a":{"version":"1.0.0"}}
            });
            fs::write(&path, data.to_string()).unwrap();
            let lock = Shrinkwrap::load_for_inspection(root).unwrap();
            assert_eq!(lock.packages.contains_key("node_modules/a"), legacy);
            if !table.is_object() {
                assert_eq!(Shrinkwrap::load(root).unwrap_err().code, "EINVALIDLOCK");
            }
            assert_eq!(fs::read_to_string(&path).unwrap(), data.to_string());
        }
    }

    #[test]
    fn inspection_inference_distinguishes_unparseable_and_empty_documents() {
        use crate::Shrinkwrap;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("package-lock.json");
        std::fs::write(&path, "{").unwrap();
        assert_eq!(
            Shrinkwrap::load_for_inspection(tmp.path())
                .unwrap_err()
                .code,
            "ENOLOCK"
        );
        assert_eq!(Shrinkwrap::load(tmp.path()).unwrap_err().code, "EJSONPARSE");
        std::fs::write(&path, "{}").unwrap();
        assert!(Shrinkwrap::load_for_inspection(tmp.path())
            .unwrap()
            .packages
            .is_empty());
        assert_eq!(
            Shrinkwrap::load(tmp.path()).unwrap_err().code,
            "EINVALIDLOCK"
        );
    }
}
