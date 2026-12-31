//! npm/cli cache.js npx subcommands. Resolve keys only against directory entries.
use super::{Config, Kind, Path, Value, npa};
use modpkg_arborist::case_insensitive_map::{CaseInsensitiveMap, Key};
use modpkg_arborist::{Arborist, Shrinkwrap};
use std::{fs, io::IsTerminal, path::PathBuf};

fn read_json(path: &Path) -> Option<Value> {
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let raw = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    // Both read-package.js and Arborist shrinkwrap.js read as UTF-8.
    // Only this read-only inspection can substitute replacement characters.
    serde_json::from_str(&String::from_utf8_lossy(raw)).ok()
}

fn read_object(path: &Path) -> Option<Value> {
    read_json(path).filter(Value::is_object)
}

fn request_metadata(pkg: &Value) -> Option<&Value> {
    let npx = &pkg["_npx"];
    if npx.is_null() || npx == false || npx == "" || npx.as_f64() == Some(0.0) {
        return None;
    }
    Some(npx)
}

fn description(pkg: &Value) -> Result<String, String> {
    let Some(npx) = request_metadata(pkg) else {
        return Ok("(unknown)".into());
    };
    // cache.js calls Array.join directly. A malformed _npx is distinct
    // from a valid package with no cached request metadata.
    let missing = |kind: &str| format!("Cannot read properties of {kind} (reading 'join')");
    let packages = match npx.get("packages") {
        None => return Err(missing("undefined")),
        Some(Value::Null) => return Err(missing("null")),
        Some(Value::Array(packages)) => packages,
        Some(_) => return Err("pkg._npx.packages.join is not a function".into()),
    };
    let mut result = String::new();
    for (i, value) in packages.iter().enumerate() {
        if i > 0 {
            result.push_str(", ");
        }
        result.push_str(&modpkg_package_json::field_label(value)?);
    }
    Ok(result)
}

fn style(color: bool, code: u8, s: &str) -> String {
    let safe = s.chars().filter(|c| !c.is_control()).collect::<String>();
    if color {
        format!("\x1b[{code}m{safe}\x1b[39m")
    } else {
        safe
    }
}

fn info(path: &Path, pkg: &Value, color: bool) -> Option<Vec<String>> {
    // npm 12 Shrinkwrap.#filenameSet loads package-lock.json for the
    // virtual tree. A legacy shrinkwrap neither supplies nor overrides it.
    let mut raw = read_object(&path.join("package-lock.json"))?;
    // A legacy npx lock may point to a sibling of the cache entry.
    // Display these paths lexically, without loading or following outside links.
    let mut links = CaseInsensitiveMap::<String>::from_iter([]);
    if raw["packages"].is_null()
        && let Some(deps) = raw["dependencies"].as_object_mut()
    {
        deps.retain(|name, item| {
            if let Some(link) = item["version"]
                .as_str()
                .and_then(|v| v.strip_prefix("file:"))
                .filter(|link| !link.ends_with(".tgz"))
            {
                links.set(Key::Text(name.clone()), link.to_string());
                false
            } else {
                true
            }
        });
    }
    let lock = Shrinkwrap::from_json(raw).ok()?;
    // load-virtual.js can fall back to the root lock record. cache.js
    // still inspects the original JSON value for request metadata.
    let manifest = pkg.is_object().then(|| pkg.clone());
    let tree = Arborist::load_from_shrinkwrap(lock, manifest).ok()?;
    // cache.js looks up tree.children, whose names follow Arborist's
    // case-insensitive keys even on a case-sensitive filesystem.
    let children = tree.child_index("");
    let child = |name: &str| children.get(Key::Text(name)).copied();
    let mut out = vec![];
    if let Some(npx) = request_metadata(pkg) {
        out.push("packages:".to_string());
        let mut add = |spec: &str| {
            let parsed = npa(spec, path).ok()?;
            let mut line = format!("- {}", style(color, 36, spec));
            if parsed.kind != Kind::Directory {
                let id = child(parsed.name.as_deref()?)?.pkgid();
                line.push_str(&format!(" ({})", style(color, 34, &id)));
            }
            out.push(line);
            Some(())
        };
        // Unlike ls, info uses for-of. Strings are iterable, whereas
        // missing or non-iterable request lists invalidate this entry.
        match &npx["packages"] {
            Value::Array(items) => {
                for item in items {
                    add(item.as_str()?)?;
                }
            }
            Value::String(text) => {
                for ch in text.chars() {
                    add(ch.encode_utf8(&mut [0; 4]))?;
                }
            }
            _ => return None,
        }
    } else {
        out.push("packages: (unknown)".to_string());
        out.push("dependencies:".to_string());
        let mut add = |name: &str| {
            let node = child(name);
            let link = links
                .get(Key::Text(name))
                .map(String::as_str)
                .or_else(|| node?.target.as_deref());
            let id = if let Some(link) = link {
                // Resolve the displayed lock location lexically. Never open a link target.
                let mut full = PathBuf::new();
                for component in path.join(link).components() {
                    match component {
                        std::path::Component::ParentDir => {
                            full.pop();
                        }
                        c => full.push(c),
                    }
                }
                full.display().to_string()
            } else {
                node?.pkgid()
            };
            out.push(format!("- {}", style(color, 36, &id)));
            Some(())
        };
        // cache.js uses for-in. Integer keys precede named properties,
        // and array/string declarations enumerate their own indices.
        if let Some(map) = pkg["dependencies"].as_object() {
            let mut names: Vec<_> = map.keys().collect();
            names.sort_by_key(|key| modpkg_cli::display::array_index(key).unwrap_or(u32::MAX));
            for name in names {
                add(name)?;
            }
        } else {
            let len = match &pkg["dependencies"] {
                Value::Array(items) => items.len(),
                Value::String(text) => text.encode_utf16().count(),
                _ => 0,
            };
            for i in 0..len {
                add(&i.to_string())?;
            }
        }
    }
    Some(out)
}

pub(super) fn run(cfg: &Config, args: &[String], force: bool) -> Result<(), String> {
    let Some((cmd, keys)) = args.split_first() else {
        return Err(super::usage(""));
    };
    let action = cmd.as_str();
    if !matches!(action, "ls" | "info" | "rm") || (action == "info" && keys.is_empty()) {
        return Err(super::usage(""));
    }
    let root = cfg.cache().with_file_name("_npx");
    let dry = cfg.get("dry-run") == Some("true");
    if action == "rm" {
        if keys.is_empty() && !force {
            return Err(super::usage(
                "Please use --force to remove entire npx cache",
            ));
        }
        super::validate_root(cfg, &root)?;
    }
    match root.symlink_metadata() {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err("Invalid npx cache directory".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if action != "rm" || !keys.is_empty() || dry {
                println!("npx cache does not exist");
            }
            return Ok(());
        }
        Err(e) => return Err(e.to_string()),
    }
    if action == "rm" && keys.is_empty() && !dry {
        return fs::remove_dir_all(root).map_err(|e| e.to_string());
    }
    let mut dirs = Vec::new();
    for entry in fs::read_dir(&root).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        // cache.js enumerates directory entries before loading package.json.
        // An ordinary file is invalid for inspection, never a removal target.
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if (kind.is_dir() || (action != "rm" && kind.is_file()))
            && let Ok(name) = entry.file_name().into_string()
            && !name.chars().any(char::is_control)
        {
            dirs.push(name)
        }
    }
    dirs.sort();
    let mut selected = Vec::new();
    if action == "ls" || keys.is_empty() {
        selected.extend(&dirs);
    } else {
        for key in keys {
            let mut matches = dirs.iter().filter(|id| id.starts_with(key));
            let first = matches.next();
            let Some(id) =
                first.filter(|id| !key.is_empty() && (*id == key || matches.next().is_none()))
            else {
                return Err(super::usage(&format!(
                    "Invalid npx key {}",
                    style(false, 0, key)
                )));
            };
            if !selected.contains(&id) {
                selected.push(id);
            }
        }
    }
    // All three commands enumerate the selected object with for-in.
    // Integer keys sort first, other keys keep their first selection order.
    selected.sort_by_key(|id| modpkg_cli::display::array_index(id).unwrap_or(u32::MAX));
    let color = cfg.color_for_tty(std::io::stdout().is_terminal());
    for id in selected {
        let path = root.join(id);
        if action == "rm" {
            println!("Removing npx key at {}", path.display());
            if !dry {
                fs::remove_dir_all(path).map_err(|e| e.to_string())?;
            }
            continue;
        }
        let pkg = read_json(&path.join("package.json"));
        if action == "ls" {
            // PackageJson.load only parses the JSON. Even a null manifest
            // reaches pkg?._npx and is reported as an unknown request.
            let desc = match pkg {
                None => "(empty/invalid)".to_owned(),
                Some(p) => description(&p)?,
            };
            println!("{id}: {}", style(false, 0, &desc));
            continue;
        }
        let lines = pkg
            // Accessing pkg._npx throws only for null, unlike pkg?._npx in ls.
            .filter(|pkg| !pkg.is_null())
            .and_then(|pkg| info(&path, &pkg, color));
        let valid = if lines.is_some() {
            style(color, 32, "valid")
        } else {
            style(color, 31, "invalid")
        };
        println!("{valid} npx cache entry with key {}", style(color, 34, id));
        println!(
            "location: {}",
            style(color, 34, &path.display().to_string())
        );
        if let Some(lines) = lines {
            println!("{}", lines.join("\n"));
        }
        println!();
    }
    Ok(())
}
