//! @npmcli/package-json/lib/normalize.js. Apply only the steps selected by
//! normalizeSteps or fixSteps. Raw load / save never implicitly rewrites fields.
use crate::PackageJson;
use modpkg_hosted_git_info::from_url;
use modpkg_node_semver::{Options, SemVer};
use serde_json::{Map, Value, json};
use std::path::{Component, Path};

fn normalize_bin(data: &mut Value, root: Option<&Path>) -> Result<(), String> {
    if let Some(root) = root
        && data["bin"].is_null()
        && let Some(dir) = data["directories"]["bin"]
            .as_str()
            .filter(|s| !s.is_empty())
    {
        let mut path = root.to_owned();
        for component in Path::new(dir).components() {
            match component {
                Component::CurDir => continue,
                Component::Normal(part) => path.push(part),
                _ => return Err("Invalid directories.bin".into()),
            }
            if path.is_symlink() {
                return Err("Refusing symlinked directories.bin".into());
            }
        }
        let mut result = Map::new();
        if path.is_dir() {
            let walk = walkdir::WalkDir::new(path)
                .sort_by_file_name()
                .into_iter()
                .filter_entry(|e| {
                    e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.')
                });
            for item in walk {
                let item = item.map_err(|e| e.to_string())?;
                if item.file_type().is_file() {
                    let relative = item.path().strip_prefix(root).map_err(|e| e.to_string())?;
                    result.insert(
                        item.file_name().to_string_lossy().into_owned(),
                        relative.to_string_lossy().replace('\\', "/").into(),
                    );
                }
            }
        }
        data["bin"] = result.into();
    } else if data.get("bin").is_some() {
        let bins: Map<_, _> = modpkg_bin_links::bins(data)
            .into_iter()
            .map(|(k, p)| (k, Value::String(p.to_string_lossy().replace('\\', "/"))))
            .collect();
        if bins.is_empty() {
            data.as_object_mut().unwrap().shift_remove("bin");
        } else {
            data["bin"] = bins.into();
        }
    }
    Ok(())
}

fn bundles(data: &mut Map<String, Value>) {
    let Some(bundle) = data.get("bundleDependencies") else {
        return;
    };
    let deps = match bundle {
        Value::Bool(false) => vec![],
        Value::Bool(true) => data
            .get("dependencies")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|m| m.keys().cloned())
            .collect(),
        Value::Object(m) => m.keys().cloned().collect(),
        Value::Array(_) => return,
        _ => {
            data.shift_remove("bundleDependencies");
            return;
        }
    };
    data.insert("bundleDependencies".into(), json!(deps));
}

fn scripts(data: &mut Map<String, Value>, fix: bool) {
    let Some(map) = data.get_mut("scripts").and_then(Value::as_object_mut) else {
        data.shift_remove("scripts");
        return;
    };
    map.retain(|_, v| v.is_string());
    if fix {
        for v in map.values_mut() {
            let s = v.as_str().unwrap();
            let path = s
                .strip_prefix("./")
                .or_else(|| s.strip_prefix(".\\"))
                .unwrap_or(s);
            if let Some(rest) = path
                .strip_prefix("node_modules")
                .and_then(|s| s.strip_prefix(['/', '\\']))
                .and_then(|s| s.strip_prefix(".bin"))
                .and_then(|s| s.strip_prefix(['/', '\\']))
            {
                *v = rest.into()
            }
        }
    }
}

fn valid_name(name: &str) -> bool {
    let encoded = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b))
    };
    if let Some((scope, pkg)) = name.strip_prefix('@').and_then(|s| s.split_once('/')) {
        return !scope.is_empty() && !pkg.is_empty() && encoded(scope) && encoded(pkg);
    }
    !name.starts_with('.')
        && encoded(name)
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "node_modules" | "favicon.ico"
        )
}

fn repository(data: &mut Value) {
    if let Some(first) = data["repositories"].as_array().and_then(|v| v.first()) {
        data["repository"] = first.clone()
    }
    if let Some(url) = data["repository"].as_str().filter(|v| !v.is_empty()) {
        data["repository"] = json!({"type":"git","url":url})
    }
    if let Some(host) = data["repository"]["url"].as_str().and_then(from_url) {
        data["repository"]["url"] = if host.representation == "shortcut" {
            host.render("https", false, false)
        } else {
            host.to_string()
        }
        .into()
    }
}

fn dependencies(data: &mut Map<String, Value>) {
    for kind in ["dependencies", "devDependencies", "optionalDependencies"] {
        let Some(deps) = data.get_mut(kind) else {
            continue;
        };
        if let Some(s) = deps.as_str() {
            *deps = Value::Array(
                s.split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|s| !s.is_empty())
                    .map(Value::from)
                    .collect(),
            )
        }
        if let Some(a) = deps.as_array() {
            let mut out = Map::new();
            for s in a.iter().filter_map(Value::as_str).map(str::trim) {
                let split = s
                    .char_indices()
                    .find(|&(i, c)| {
                        i > 0 && (c.is_whitespace() || matches!(c, '@' | '<' | '>' | '='))
                    })
                    .map_or(s.len(), |(i, _)| i);
                let (name, spec) = s.split_at(split);
                out.insert(name.into(), spec.trim_start_matches('@').trim().into());
            }
            *deps = out.into()
        }
        if kind == "optionalDependencies" {
            continue;
        }
        let Some(map) = deps.as_object_mut() else {
            data.shift_remove(kind);
            continue;
        };
        map.retain(|_, v| v.is_string());
        for v in map.values_mut() {
            if let Some(host) = v.as_str().and_then(from_url) {
                *v = host.to_string().into()
            }
        }
        if map.is_empty() {
            data.shift_remove(kind);
        }
    }
}

impl PackageJson {
    /// The synchronous normalization path preserves upstream metadata.
    pub fn sync_normalize(&mut self) -> Result<(), String> {
        let data = self
            .content
            .as_object_mut()
            .ok_or("Can not normalize without content")?;
        if let (Some(name), Some(version)) = (
            data.get("name").and_then(Value::as_str),
            data.get("version").and_then(Value::as_str),
        ) && !name.is_empty()
            && !version.is_empty()
        {
            data.insert("_id".into(), format!("{name}@{version}").into());
        }
        if let Some(value) = data.shift_remove("bundledDependencies") {
            data.entry("bundleDependencies").or_insert(value);
        }
        bundles(data);
        if !data
            .get("overrides")
            .and_then(Value::as_object)
            .is_some_and(|v| !v.is_empty())
        {
            data.shift_remove("overrides");
        }
        if let Some(optional) = data.get("optionalDependencies").and_then(Value::as_object) {
            let names = optional.keys().cloned().collect::<Vec<_>>();
            if let Some(deps) = data.get_mut("dependencies").and_then(Value::as_object_mut) {
                for name in names {
                    deps.shift_remove(&name);
                }
                if deps.is_empty() {
                    data.shift_remove("dependencies");
                }
            }
        }
        scripts(data, false);
        if let Some(url) = data
            .get("funding")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            data.insert("funding".into(), json!({"url":url}));
        }
        Ok(())
    }

    pub fn normalize(&mut self) -> Result<(), String> {
        let data = self
            .content
            .as_object_mut()
            .ok_or("Can not normalize without content")?;
        data.retain(|key, _| !key.starts_with('_'));
        normalize_bin(&mut self.content, self.filename.parent())?;
        self.sync_normalize()
    }

    pub fn fix(&mut self) -> Result<(), String> {
        let mut next = self.content.clone();
        if !next.is_object() {
            return Err("Can not normalize without content".into());
        }
        normalize_bin(&mut next, None)?;
        let name = match &next["name"] {
            Value::String(s) => s.trim(),
            Value::Null | Value::Bool(false) => "",
            _ => return Err("name field must be a string.".into()),
        };
        if !valid_name(name) {
            return Err(format!("Invalid name: {name:?}"));
        }
        next["name"] = name.into();
        let version = match &next["version"] {
            Value::Null | Value::Bool(false) => String::new(),
            Value::String(s) if s.is_empty() => String::new(),
            Value::String(s) => SemVer::parse_with(
                s,
                Options {
                    loose: true,
                    ..Default::default()
                },
            )
            .map_err(|_| format!("Invalid version: {s:?}"))?
            .to_string(),
            v => return Err(format!("Invalid version: {v}")),
        };
        next["version"] = version.into();
        repository(&mut next);
        let data = next.as_object_mut().unwrap();
        bundles(data);
        scripts(data, true);
        dependencies(data);
        self.content = next;
        Ok(())
    }
}
