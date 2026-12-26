//! Ordinary registry dependency path for install, update and uninstall.
use super::ci::{config, reify};
use modpkg_arborist::{Arborist, Error};
use modpkg_npm_package_arg::{Kind, npa};
use serde_json::Value;
use std::{fs, io::Write, path::Path};

fn stage(path: &str, value: &Value) -> Result<tempfile::NamedTempFile, String> {
    let mut f = tempfile::NamedTempFile::new_in(".").map_err(|e| e.to_string())?;
    if let Ok(m) = fs::symlink_metadata(path) {
        if !m.is_file() {
            return Err(format!("Refusing to replace {path}"));
        }
        f.as_file()
            .set_permissions(m.permissions())
            .map_err(|e| e.to_string())?;
    }
    serde_json::to_writer_pretty(&mut f, value).map_err(|e| e.to_string())?;
    f.write_all(b"\n").map_err(|e| e.to_string())?;
    Ok(f)
}
pub fn install(cmd: &str, args: &[String]) -> Result<(), String> {
    let mut flags = Vec::new();
    let mut specs = Vec::new();
    let mut lock_only = false;
    let mut dev = false;
    let mut exact = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--package-lock-only" => lock_only = true,
            "-D" | "--save-dev" => dev = true,
            "-E" | "--save-exact" => exact = true,
            "--registry" | "--cache" | "--min-release-age" | "--before" => {
                flags.push(a.clone());
                flags.push(it.next().ok_or("EUSAGE: expected value")?.clone())
            }
            s if s.starts_with('-') => flags.push(a.clone()),
            _ => specs.push(a.clone()),
        }
    }
    let cfg = config(&flags)?;
    let mut root: Value =
        serde_json::from_slice(&fs::read("package.json").map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if !root.is_object() {
        return Err("EJSONPARSE: expected a manifest".into());
    }
    let original = root.clone();
    let arb = Arborist::new(".");
    let lock = if Path::new("package-lock.json")
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        let data: Value =
            serde_json::from_slice(&fs::read("package-lock.json").map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        if data["lockfileVersion"] != 3
            || data.get("patches").is_some()
            || data.get("packageExtensionsHash").is_some()
            || data.get("npmExtensionHash").is_some()
        {
            return Err("ENOTSUP: changing this lockfile format is unsupported".into());
        }
        Some(arb.load_virtual().map_err(|e| e.to_string())?)
    } else {
        None
    };
    let mut updates = Vec::new();
    let mut selected = std::collections::HashMap::new();
    let sections = [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ];
    for section in sections {
        if let Some(v) = root.get(section)
            && !v.is_object()
        {
            return Err(format!("EINVALIDPACKAGEDATA: {section}"));
        }
    }
    if cmd == "uninstall" && specs.is_empty() {
        return Err("EUSAGE: missing package name".into());
    }
    if cmd == "update" && specs.is_empty() {
        for section in sections {
            if let Some(map) = root[section].as_object() {
                updates.extend(map.keys().cloned())
            }
        }
    }
    for spec in specs {
        let arg = npa(&spec, Path::new(".")).map_err(|e| e.to_string())?;
        let name = arg.name.ok_or("EUSAGE: expected package name")?;
        if !matches!(arg.kind, Kind::Range | Kind::Version | Kind::Tag) {
            return Err("ENOTSUP: only registry specs supported".into());
        }
        if cmd == "uninstall" {
            for section in sections {
                if let Some(map) = root.get_mut(section).and_then(Value::as_object_mut) {
                    map.shift_remove(&name);
                    if map.is_empty() {
                        root.as_object_mut().unwrap().shift_remove(section);
                    }
                }
            }
        } else if cmd == "update" {
            updates.push(name)
        } else {
            let wanted = if spec == name {
                "latest"
            } else {
                &arg.raw_spec
            };
            let manifest = modpkg_pacote::registry::manifest(&cfg, &name, wanted)?;
            let version = manifest["version"].as_str().ok_or("missing version")?;
            let save = if exact {
                version.to_owned()
            } else if arg.kind == Kind::Range && spec != name {
                arg.raw_spec
            } else {
                format!("^{version}")
            };
            let section = if dev || root["devDependencies"].get(&name).is_some() {
                "devDependencies"
            } else {
                "dependencies"
            };
            if dev && let Some(m) = root.get_mut("dependencies").and_then(Value::as_object_mut) {
                m.shift_remove(&name);
            }
            root[section][&name] = save.into();
            root[section].as_object_mut().unwrap().sort_keys();
            selected.insert(name.clone(), manifest);
            updates.push(name);
        }
    }
    let ideal =
        Arborist::build_ideal_tree_with_updates(root.clone(), lock.as_ref(), &updates, |edge| {
            if edge.from.is_empty()
                && let Some(pkg) = selected.remove(&edge.name)
            {
                return Ok(pkg);
            }
            modpkg_pacote::registry::manifest(&cfg, &edge.name, &edge.spec)
                .map_err(|e| Error::new("EFETCH", e))
        })
        .map_err(|e| e.to_string())?;
    let resolved = ideal.lockfile_v3().map_err(|e| e.to_string())?;
    let lock_file = stage("package-lock.json", &resolved)?;
    let pkg_file = if root != original {
        Some(stage("package.json", &root)?)
    } else {
        None
    };
    if !lock_only {
        reify(&cfg, Some(ideal))?
    }
    if let Some(f) = pkg_file {
        f.persist("package.json").map_err(|e| e.to_string())?;
    }
    lock_file
        .persist("package-lock.json")
        .map_err(|e| e.to_string())?;
    Ok(())
}
