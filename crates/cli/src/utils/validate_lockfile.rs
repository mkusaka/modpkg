//! npm/cli lib/utils/validate-lockfile.js. Frozen validation happens in
//! Arborist. Build additional diagnostics only when it rejects a lock.
use modpkg_arborist::{Arborist, Error, Inventory, Node};
use serde_json::Value;
use std::{fs, path::Path};

// Node.version returns an empty string for an unversioned manifest.
// Use the resolved version field for links to local packages.
fn version(node: &Node) -> &str {
    node.version.as_deref().unwrap_or_default()
}

fn id(node: &Node) -> String {
    format!("{}@{}", node.name, version(node))
}

fn validate_lockfile(locked: &Inventory, ideal: &Inventory) -> Vec<String> {
    let mut errors = Vec::new();
    for (key, entry) in ideal.iter() {
        let Some(lock) = locked.get(key) else {
            errors.push(format!("Missing: {} from lock file", id(entry)));
            continue;
        };
        if version(entry) != version(lock) {
            errors.push(format!(
                "Invalid: lock file's {} does not satisfy {}",
                id(lock),
                id(entry)
            ));
        }
        let before = &lock.package["patched"];
        let after = &entry.package["patched"];
        if ["integrity", "path"].iter().any(|&k| before[k] != after[k]) {
            errors.push(if before.is_null() {
                format!("Invalid: package.json declares a patch for {} that the lock file does not record (it may have been skipped with --ignore-patch-failures). Fix the patch and reinstall, or remove its patchedDependencies entry",id(entry))
            } else if after.is_null(){
                format!("Invalid: lock file records a patch for {} that package.json no longer declares",id(lock))
            } else {
                format!("Invalid: patch for {} does not match the patch recorded in the lock file",id(entry))
            });
        }
    }
    errors
}

fn diagnostics(arb: &Arborist, patch: bool) -> Result<Vec<String>, Error> {
    let locked = arb.load_virtual_for_install()?;
    if patch {
        let mut ideal = arb.load_virtual_for_install()?;
        arb.resolve_patches(&mut ideal)?;
        return Ok(validate_lockfile(&locked.inventory, &ideal.inventory));
    }
    // Only exact root requirements have a knowable ideal version without
    // fetching registry data. Keep the original error for unresolved ranges.
    let mut ideal = Inventory::default();
    if let Some(root) = locked.root() {
        for edge in root.edges_out.values() {
            if edge.optional() {
                continue;
            }
            if let Some(version) = modpkg_node_semver::valid(&edge.spec) {
                let location = format!("node_modules/{}", edge.name);
                let mut metadata = locked
                    .inventory
                    .get(&location)
                    .map(|node| node.package.clone())
                    .unwrap_or_default();
                metadata["version"] = version.into();
                ideal.add(Node::new(&location, metadata)?);
            }
        }
    }
    Ok(validate_lockfile(&locked.inventory, &ideal))
}

// CI compares full inventories, including both a link and its target.
// Rebuild on a frozen validation failure without network or lifecycle
// access. In offline mode pacote may resolve requests from the local cache.
fn cached_diagnostics(arb: &Arborist, cfg: &modpkg_config::Config) -> Result<Vec<String>, Error> {
    let locked = arb.load_virtual_for_install()?;
    let Some(root) = locked.root() else {
        return Ok(Vec::new());
    };
    if !cfg.offline()
        && !root
            .edges_out
            .values()
            .any(|e| e.spec.starts_with("file:") || e.spec.starts_with("./"))
    {
        return Ok(Vec::new());
    }
    let local =
        Arborist::new(&arb.path).with_install_links(cfg.get("install-links") == Some("true"));
    let local = if cfg.get("allow-directory") == Some("none") {
        local.with_locked_directories(Some(&locked))
    } else {
        local.with_root_directories(Some(&locked))
    };
    let ideal = local.build_ideal_tree_at(root.package.clone(), Some(&locked), &[], |edge| {
        if !cfg.offline() {
            return Err(Error::new("EFETCH", "No network access during lockfile validation"));
        }
        modpkg_pacote::registry::manifest(cfg, &edge.name, &edge.spec).map_err(|err| {
            // endpoint rejects credentials, query strings and unsafe paths.
            // Never format a registry URL directly from configuration.
            if err.starts_with("ENOTCACHED")
                && let Ok(url) = modpkg_npm_registry_fetch::endpoint(
                    cfg.registry_for(&edge.name),
                    &edge.name.replace('/', "%2f"),
                )
            {
                return Error::new("ENOTCACHED", format!("request to {url} failed: cache mode is 'only-if-cached' but no cached response is available."));
            }
            Error::new("EFETCH", "Cannot resolve the cached package")
        })
    })?;
    Ok(validate_lockfile(&locked.inventory, &ideal.inventory))
}

pub fn explain(arb: &Arborist, error: Error, cfg: &modpkg_config::Config) -> String {
    match error.code {
        "ENOLOCK" => crate::commands::ci::missing_lock_error(),
        // npm ci turns loadVirtual failures into the same usage error as
        // an absent lock. Keep errors from other files (e.g. package.json).
        "EINVALIDLOCK" | "ELOCKFILEVERSION"
            if arb
                .load_virtual_for_install()
                .is_err_and(|e| e.code == error.code) =>
        {
            crate::commands::ci::missing_lock_error()
        }
        "EJSONPARSE"
            if modpkg_arborist::Shrinkwrap::load(&arb.path)
                .is_err_and(|e| e.code == "EJSONPARSE") =>
        {
            crate::commands::ci::missing_lock_error()
        }
        "EUSAGE" | "EPATCHINTEGRITY" => {
            if error.code == "EUSAGE" {
                match cached_diagnostics(arb, cfg) {
                    Ok(errors) if !errors.is_empty() => {
                        return crate::commands::ci::stale_lock_error(&errors);
                    }
                    Err(miss) if miss.code == "ENOTCACHED" => return miss.to_string(),
                    _ => {}
                }
            }
            let mut message = format!(
                "{}: `mod ci` requires package.json and package-lock.json to be in sync. {}",
                error.code, error.message
            );
            if let Ok(errors) = diagnostics(arb, error.code == "EPATCHINTEGRITY") {
                for detail in errors {
                    message.push('\n');
                    message.push_str(&detail);
                }
            }
            message
        }
        _ => error.to_string(),
    }
}

// hash in workspaces/arborist/lib/package-extensions.js sorts object keys
// recursively. Array order and version ranges must be preserved.
fn extension_hash(raw: &Value) -> Result<String, String> {
    modpkg_arborist::package_extensions::canonical_hash(raw).map_err(|e| e.to_string())
}

fn validate_package_extensions(lock: &Value, rules: Option<&Value>) -> Result<(), String> {
    let expected = rules.map(extension_hash).transpose()?;
    match (
        lock["packages"][""]["packageExtensionsHash"]
            .as_str()
            .or_else(|| lock["packageExtensionsHash"].as_str()),
        expected.as_deref(),
    ) {
        (None, Some(_)) => return Err("Missing: packageExtensions state from lock file".into()),
        (Some(_), None) => {
            return Err(
                "Invalid: lock file records packageExtensions state but package.json has none"
                    .into(),
            );
        }
        (Some(a), Some(b)) if a != b => {
            return Err(
                "Invalid: packageExtensions in package.json do not match the lock file".into(),
            );
        }
        _ => (),
    }
    let extensions = modpkg_arborist::package_extensions::PackageExtensions::new(rules)
        .map_err(|e| format!("Invalid: {}", e.message))?;
    for (location, pkg) in lock["packages"].as_object().into_iter().flatten() {
        if !location.split('/').any(|s| s == "node_modules") || pkg["link"] == true {
            continue;
        }
        let folder = location.rsplit("node_modules/").next().unwrap_or_default();
        let name = pkg["name"].as_str().unwrap_or(folder);
        let version = pkg["version"].as_str().unwrap_or("undefined");
        let matched = extensions
            .selector(name, version)
            .map_err(|e| format!("Invalid: {}", e.message))?;
        let applied = &pkg["packageExtensionsApplied"];
        if !applied.is_null() && matched.is_none_or(|s| applied["selector"] != s.key.as_str()) {
            return Err(format!(
                "Invalid: stale packageExtensions provenance for {folder}@{version}"
            ));
        }
    }
    Ok(())
}

fn validate_npm_extension(
    lock: Option<&str>,
    provenance: bool,
    file: Option<&str>,
) -> Result<(), String> {
    match (lock, file) {
        (None, Some(_)) => Err("Missing: .npm-extension state from lock file".into()),
        (Some(a), Some(b)) if a != b => {
            Err("Invalid: .npm-extension file does not match the lock file".into())
        }
        (_, None) if lock.is_some() || provenance => Err(
            "Invalid: lock file records .npm-extension state but no .npm-extension file is present"
                .into(),
        ),
        _ => Ok(()),
    }
}

// Discovery only. Never import an extension or follow a link to its source.
pub fn extension_state(
    root: &Value,
    cfg: &modpkg_config::Config,
    inspect_lock: bool,
) -> Result<(), String> {
    // validate_cli rejects non-project configuration. Keep interpolated
    // paths out of discovery and diagnostics, even for an explicit option.
    let configured = cfg.get("extension-file").filter(|v| *v != "null");
    if configured.is_some() && cfg.interpolated("extension-file") {
        return Err("ENPMEXTENSIONCONFIG: interpolated extension-file path".into());
    }
    // Windows canonical paths may carry a verbatim prefix. Make a local
    // path relative before discover checks each component without following
    // links. Preserve outside paths for its containment check.
    let file = if let Some(path) = configured.map(Path::new) {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let selected = path.strip_prefix(&cwd).unwrap_or(path);
        Some(if selected.as_os_str().is_empty() {
            path
        } else {
            selected
        })
    } else {
        None
    };
    let extension = modpkg_arborist::npm_extension::discover(Path::new("."), file);
    let declarations = root.get("packageExtensions");
    if !inspect_lock && matches!(&extension, Ok(None)) && declarations.is_none() {
        return Ok(());
    }
    let path = Path::new("package-lock.json");
    if !path.is_file() {
        return Ok(());
    }
    // CI.exec loads the virtual tree before reporting extension errors.
    // A malformed lock therefore takes precedence over discovery failures.
    let missing = crate::commands::ci::missing_lock_error;
    let data = fs::read(path).map_err(|_| missing())?;
    let lock: Value = serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))
        .map_err(|_| missing())?;
    let mut errors = Vec::new();
    if let Err(detail) = validate_package_extensions(&lock, declarations) {
        errors.push(detail);
    }
    let hash = match extension {
        Ok(source) => source.map(|source| source.hash),
        Err(error) => {
            errors.push(format!("Invalid: {}", error.message));
            None
        }
    };
    let provenance = lock["packages"]
        .as_object()
        .is_some_and(|pkgs| pkgs.values().any(|p| !p["npmExtensionApplied"].is_null()));
    let recorded = lock["npmExtensionHash"].as_str();
    if let Err(detail) = validate_npm_extension(recorded, provenance, hash.as_deref()) {
        errors.push(detail);
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(crate::commands::ci::stale_lock_error(&errors))
    }
}

#[cfg(test)]
mod tests {
    // npm/cli test/lib/utils/validate-lockfile.js
    use super::*;
    use serde_json::json;

    fn inventory(entries: &[(&str, &str, Value)]) -> Inventory {
        let mut inventory = Inventory::default();
        for (key, version, patch) in entries {
            inventory.add(Node::new(key, json!({"version":version,"patched":patch})).unwrap());
        }
        inventory
    }

    #[test]
    fn compare_inventories_by_location() {
        let entries = [
            ("foo", "1.0.0", Value::Null),
            ("bar", "2.0.0", Value::Null),
            ("baz", "3.0.0", Value::Null),
        ];
        let a = inventory(&entries[..2]);
        let b = inventory(&entries);
        assert!(validate_lockfile(&a, &a).is_empty());
        assert!(validate_lockfile(&b, &a).is_empty());
        assert_eq!(
            validate_lockfile(&a, &b),
            ["Missing: baz@3.0.0 from lock file"]
        );
        assert_eq!(
            validate_lockfile(&Inventory::default(), &b),
            [
                "Missing: foo@1.0.0 from lock file",
                "Missing: bar@2.0.0 from lock file",
                "Missing: baz@3.0.0 from lock file"
            ]
        );
        let other = inventory(&[("foo", "2.0.0", Value::Null), ("bar", "3.0.0", Value::Null)]);
        assert_eq!(
            validate_lockfile(&a, &other),
            [
                "Invalid: lock file's foo@1.0.0 does not satisfy foo@2.0.0",
                "Invalid: lock file's bar@2.0.0 does not satisfy bar@3.0.0"
            ]
        );
        let nested = inventory(&[("node_modules/x/node_modules/foo", "1.0.0", Value::Null)]);
        assert_eq!(
            validate_lockfile(&a, &nested),
            ["Missing: foo@1.0.0 from lock file"]
        );
    }

    #[test]
    fn compare_patch_integrity_path_and_declaration() {
        let patch = |name: &str, hash: &str| json!({"path":format!("patches/{name}.patch"),"integrity":format!("sha512-{hash}")});
        let locked = inventory(&[
            ("foo", "1.0.0", patch("foo", "aaa")),
            ("bar", "2.0.0", patch("bar", "bbb")),
            ("baz", "3.0.0", Value::Null),
        ]);
        let ideal = inventory(&[
            ("foo", "1.0.0", patch("foo", "CHANGED")),
            ("bar", "2.0.0", patch("moved", "bbb")),
            ("baz", "3.0.0", patch("baz", "ccc")),
        ]);
        assert!(validate_lockfile(&locked, &locked).is_empty());
        assert_eq!(
            validate_lockfile(&locked, &ideal),
            [
                "Invalid: patch for foo@1.0.0 does not match the patch recorded in the lock file",
                "Invalid: patch for bar@2.0.0 does not match the patch recorded in the lock file",
                "Invalid: package.json declares a patch for baz@3.0.0 that the lock file does not record (it may have been skipped with --ignore-patch-failures). Fix the patch and reinstall, or remove its patchedDependencies entry"
            ]
        );
        let plain = inventory(&[("foo", "1.0.0", Value::Null)]);
        assert_eq!(
            validate_lockfile(&locked, &plain),
            [
                "Invalid: lock file records a patch for foo@1.0.0 that package.json no longer declares"
            ]
        );
    }

    #[test]
    fn extension_state_including_orphaned_provenance() {
        let h = Some("h");
        validate_npm_extension(h, false, h).unwrap();
        validate_npm_extension(None, false, None).unwrap();
        assert_eq!(
            validate_npm_extension(None, false, h).unwrap_err(),
            "Missing: .npm-extension state from lock file"
        );
        assert_eq!(
            validate_npm_extension(Some("h1"), false, Some("h2")).unwrap_err(),
            "Invalid: .npm-extension file does not match the lock file"
        );
        for (record, provenance) in [(h, false), (None, true)] {
            assert_eq!(
                validate_npm_extension(record, provenance, None).unwrap_err(),
                "Invalid: lock file records .npm-extension state but no .npm-extension file is present"
            );
        }
    }

    #[test]
    fn package_extensions_compare_hashes_before_provenance() {
        let rules = json!({"foo@1":{"dependencies":{"bar":"^1"}}});
        let hash = extension_hash(&rules).unwrap();
        let lock = json!({"packageExtensionsHash":hash,"packages":{}});
        validate_package_extensions(&lock, Some(&rules)).unwrap();
        validate_package_extensions(&json!({}), None).unwrap();
        assert_eq!(
            validate_package_extensions(&json!({}), Some(&rules)).unwrap_err(),
            "Missing: packageExtensions state from lock file"
        );
        assert_eq!(
            validate_package_extensions(&lock, None).unwrap_err(),
            "Invalid: lock file records packageExtensions state but package.json has none"
        );
        assert_eq!(
            validate_package_extensions(&lock, Some(&json!({}))).unwrap_err(),
            "Invalid: packageExtensions in package.json do not match the lock file"
        );
        assert_eq!(
            extension_hash(&json!({"foo":{"dependencies":{"a":"1","b":"2"}}})).unwrap(),
            extension_hash(&json!({"foo":{"dependencies":{"b":"2","a":"1"}}})).unwrap()
        );
    }

    #[test]
    fn package_extension_provenance_aliases_and_conflicts() {
        let check = |rules: Value, pkg: Value| {
            let lock = json!({"packageExtensionsHash":extension_hash(&rules).unwrap(),"packages":{
                "":{"name":"root","version":"1.0.0"},
                "node_modules/my-alias":pkg
            }});
            validate_package_extensions(&lock, Some(&rules))
        };
        let alias = json!({"name":"real-pkg","version":"1.0.0","packageExtensionsApplied":{"selector":"real-pkg@1","dependencies":["bar"]}});
        check(json!({"real-pkg@1":{"dependencies":{"bar":"^1"}}}), alias).unwrap();
        let foo = json!({"name":"foo","version":"1.0.0","packageExtensionsApplied":{"selector":"foo@1","dependencies":["bar"]}});
        check(json!({"foo@1":{"dependencies":{"bar":"^1"}}}), foo.clone()).unwrap();
        assert!(
            check(json!({}), foo.clone())
                .unwrap_err()
                .contains("stale packageExtensions provenance for my-alias@1.0.0")
        );
        assert!(
            check(json!({"foo":{"devDependencies":{"a":"1"}}}), foo.clone())
                .unwrap_err()
                .contains("unsupported field")
        );
        assert!(
            check(
                json!({"foo":{"dependencies":{"a":"^1"}},"foo@1":{"dependencies":{"b":"^1"}}}),
                foo
            )
            .unwrap_err()
            .contains("Multiple packageExtensions selectors match foo@1.0.0")
        );
    }
}
