//! npm/cli lib/utils/validate-lockfile.js. Frozen validation happens in
//! Arborist. Build additional diagnostics only when it rejects a lock.
use modpkg_arborist::{Arborist, Error, Inventory, Node};
use serde_json::Value;
use std::{fs, path::Path};

fn id(node: &Node) -> String {
    format!(
        "{}@{}",
        node.name,
        node.version.as_deref().unwrap_or("undefined")
    )
}

fn validate_lockfile(locked: &Inventory, ideal: &Inventory) -> Vec<String> {
    let mut errors = Vec::new();
    for (key, entry) in ideal.iter() {
        let Some(lock) = locked.get(key) else {
            errors.push(format!("Missing: {} from lock file", id(entry)));
            continue;
        };
        if entry.version != lock.version {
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

pub fn explain(arb: &Arborist, error: Error) -> String {
    match error.code {
        "ENOLOCK" => {
            "EUSAGE: `mod ci` requires an existing package-lock.json with lockfileVersion >= 1"
                .into()
        }
        "EUSAGE" | "EPATCHINTEGRITY" => {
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
    let mut canonical = raw.clone();
    canonical.sort_all_objects();
    modpkg_ssri::from_data(canonical.to_string().as_bytes(), "sha512")
        .map(|h| h.to_string())
        .map_err(|e| e.to_string())
}

fn validate_package_extensions(lock: &Value, rules: Option<&Value>) -> Result<(), String> {
    let expected = rules.map(extension_hash).transpose()?;
    match (lock["packageExtensionsHash"].as_str(), expected.as_deref()) {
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
    let options = modpkg_node_semver::Options {
        loose: true,
        ..Default::default()
    };
    let mut selectors = Vec::new();
    if let Some(raw) = rules {
        let rules = raw
            .as_object()
            .ok_or("Invalid: packageExtensions must be an object")?;
        for (key, extension) in rules {
            let (name, range) = modpkg_arborist::patched_dependencies::parse_selector(key);
            if !modpkg_validate_npm_package_name::validate(name).valid_for_old_packages
                || range.is_some_and(|s| s.trim().is_empty())
            {
                return Err(format!("Invalid: invalid packageExtensions selector {key}"));
            }
            let range = range
                .map(|s| modpkg_node_semver::Range::parse_with(s, options))
                .transpose()
                .map_err(|_| format!("Invalid: invalid packageExtensions range {key}"))?;
            selectors.push((key, name, range));
            let fields = extension
                .as_object()
                .ok_or_else(|| format!("Invalid: packageExtensions[{key}] must be an object"))?;
            for (field, values) in fields {
                if !matches!(
                    field.as_str(),
                    "dependencies"
                        | "optionalDependencies"
                        | "peerDependencies"
                        | "peerDependenciesMeta"
                ) {
                    return Err(format!(
                        "Invalid: packageExtensions[{key}] has unsupported field {field}"
                    ));
                }
                let entries = values.as_object().ok_or_else(|| {
                    format!("Invalid: packageExtensions[{key}].{field} must be an object")
                })?;
                for (dep, value) in entries {
                    let invalid = if field == "peerDependenciesMeta" {
                        !value.is_object()
                    } else {
                        value.is_null() || value == false || value == "-"
                    };
                    if invalid {
                        return Err(format!(
                            "Invalid: invalid packageExtensions[{key}].{field}.{dep}"
                        ));
                    }
                }
            }
        }
    }
    for (location, pkg) in lock["packages"].as_object().into_iter().flatten() {
        if !location.split('/').any(|s| s == "node_modules") || pkg["link"] == true {
            continue;
        }
        let folder = location.rsplit("node_modules/").next().unwrap_or_default();
        let name = pkg["name"].as_str().unwrap_or(folder);
        let version = pkg["version"].as_str().unwrap_or("undefined");
        let parsed = modpkg_node_semver::SemVer::parse_with(version, options).ok();
        let mut matches = selectors.iter().filter(|(_, target, range)| {
            *target == name
                && range
                    .as_ref()
                    .is_none_or(|r| parsed.as_ref().is_some_and(|v| r.test(v)))
        });
        let matched = matches.next();
        if matches.next().is_some() {
            return Err(format!(
                "Invalid: Multiple packageExtensions selectors match {name}@{version}"
            ));
        }
        let applied = &pkg["packageExtensionsApplied"];
        if !applied.is_null()
            && matched.is_none_or(|(key, _, _)| applied["selector"] != key.as_str())
        {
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
pub fn extension_state(root: &Value, inspect_lock: bool) -> Result<(), String> {
    let mut files = Vec::new();
    for ext in ["mjs", "cjs"] {
        let file = format!(".npm-extension.{ext}");
        match fs::symlink_metadata(&file) {
            Ok(meta) if meta.is_file() => files.push((ext, file)),
            Ok(_) => return Err(format!("EUSAGE: expected a regular file for {file}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.to_string()),
        }
    }
    if files.len() > 1 {
        return Err(
            "EUSAGE: found both .npm-extension.mjs and .npm-extension.cjs; keep only one".into(),
        );
    }
    if !inspect_lock && files.is_empty() && root.get("packageExtensions").is_none() {
        return Ok(());
    }
    let path = Path::new("package-lock.json");
    if !path.is_file() {
        return Ok(());
    }
    let data = fs::read(path).map_err(|e| e.to_string())?;
    let lock: Value = serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))
        .map_err(|e| e.to_string())?;
    validate_package_extensions(&lock, root.get("packageExtensions"))
        .map_err(|e| format!("EUSAGE: {e}"))?;
    let hash = if let Some((ext, file)) = files.first() {
        let mut bytes = format!("npm-extension:v1:{ext}\n").into_bytes();
        bytes.extend(fs::read(file).map_err(|e| e.to_string())?);
        Some(
            modpkg_ssri::from_data(&bytes, "sha512")
                .map_err(|e| e.to_string())?
                .to_string(),
        )
    } else {
        None
    };
    let provenance = lock["packages"]
        .as_object()
        .is_some_and(|pkgs| pkgs.values().any(|p| !p["npmExtensionApplied"].is_null()));
    validate_npm_extension(
        lock["npmExtensionHash"].as_str(),
        provenance,
        hash.as_deref(),
    )
    .map_err(|e| format!("EUSAGE: {e}"))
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
