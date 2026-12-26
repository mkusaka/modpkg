//! Port of init-package-json/lib/default-input.js and init-package-json.js.
use modpkg_config::Config;
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};
use std::{fs, path::Path};

fn setting<'a>(cfg: &'a Config, key: &str) -> Option<&'a str> {
    cfg.get(&format!("init.{key}"))
        .filter(|s| !s.is_empty())
        .or_else(|| cfg.get(&format!("init-{}", key.replace('.', "-"))))
}

fn js_files(dir: &Path) -> Vec<String> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|s| s.ends_with(".js"))
        .collect();
    files.sort();
    files
}

fn default_input(dir: &Path, cfg: &Config, pkg: &mut Value) -> Result<(), String> {
    let basename = dir
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid package directory")?;
    let raw = pkg["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(basename);
    let name = raw.strip_prefix("node-").unwrap_or(raw);
    let mut name = name
        .strip_suffix(".js")
        .or_else(|| name.strip_suffix("-js"))
        .unwrap_or(name)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
        .to_lowercase();
    if let Some(scope) = cfg.get("scope").filter(|s| !s.is_empty()) {
        name = format!(
            "@{}/{}",
            scope.trim_start_matches('@'),
            name.rsplit('/').next().unwrap_or_default()
        );
    }
    pkg["name"] = name.clone().into();
    if pkg["version"]
        .as_str()
        .and_then(modpkg_node_semver::valid)
        .is_none()
    {
        pkg["version"] = setting(cfg, "version").unwrap_or("1.0.0").into();
    }
    if pkg["description"].is_null() {
        pkg["description"] = "".into();
    }
    if pkg["main"].is_null() {
        let files = js_files(dir);
        let main = ["index.js", "main.js", &format!("{basename}.js")]
            .into_iter()
            .find(|candidate| files.iter().any(|s| s == candidate))
            .map(str::to_owned)
            .or_else(|| files.first().cloned())
            .unwrap_or_else(|| "index.js".into());
        pkg["main"] = main.into();
    }
    if pkg["bin"].is_null()
        && !dir.join("bin").is_symlink()
        && let Some(bin) = js_files(&dir.join("bin")).first()
    {
        let command = name.rsplit('/').next().unwrap_or(&name);
        pkg["bin"] = json!({(command):format!("bin/{bin}")});
    }
    if pkg["directories"].is_null() {
        let mut directories = json!({});
        for key in ["example", "test", "doc", "lib", "man"] {
            for suffix in ["", "s"] {
                if suffix == "s" && matches!(key, "man" | "lib") {
                    continue;
                }
                let entry = format!("{key}{suffix}");
                if dir.join(&entry).is_dir() {
                    directories[key] = entry.into()
                }
            }
        }
        if directories.as_object().is_some_and(|o| !o.is_empty()) {
            pkg["directories"] = directories
        }
    }
    if pkg["scripts"].is_null() {
        let mut command = "echo \"Error: no test specified\" && exit 1";
        for (framework, cmd) in [
            ("tap", "tap test/*.js"),
            ("expresso", "expresso test"),
            ("mocha", "mocha"),
        ] {
            if dir.join("node_modules").join(framework).is_dir() {
                command = cmd
            }
        }
        pkg["scripts"] = json!({"test":command});
    }
    if pkg["keywords"].is_null() {
        pkg["keywords"] = json!([])
    }
    if pkg["author"].is_null()
        && let Some(author) = setting(cfg, "author.name")
    {
        let mut value = author.to_owned();
        if let Some(email) = setting(cfg, "author.email") {
            value.push_str(&format!(" <{email}>"))
        }
        if let Some(url) = setting(cfg, "author.url") {
            value.push_str(&format!(" ({url})"))
        }
        pkg["author"] = value.into();
    }
    if pkg["license"].is_null()
        && let Some(license) = setting(cfg, "license").filter(|s| !s.is_empty())
    {
        pkg["license"] = license.into()
    }
    if pkg["type"].is_null() {
        pkg["type"] = setting(cfg, "type").unwrap_or("commonjs").into()
    }
    if pkg["private"].is_null()
        && let Some(value) = setting(cfg, "private")
    {
        pkg["private"] = value
            .parse::<bool>()
            .map_err(|_| "Invalid init-private value")?
            .into();
    }
    Ok(())
}

pub fn prepare(
    dir: &Path,
    cfg: &Config,
    interactive: bool,
    mut ask: impl FnMut(&str, &str) -> Result<String, String>,
) -> Result<PackageJson, String> {
    let file = dir.join("package.json");
    if file.is_symlink() {
        return Err("Refusing to update a symlinked manifest".into());
    }
    let mut pkg = if file.try_exists().map_err(|e| e.to_string())? {
        PackageJson::load(dir)?
    } else {
        PackageJson::create(dir)
    };
    let old = pkg.content.clone();
    let data = &mut pkg.content;
    default_input(dir, cfg, data)?;
    if interactive {
        for (key, label) in [
            ("name", "package name"),
            ("version", "version"),
            ("description", "description"),
            ("main", "entry point"),
            ("scripts", "test command"),
            ("repository", "git repository"),
            ("keywords", "keywords"),
            ("author", "author"),
            ("license", "license"),
            ("type", "type"),
        ] {
            if !matches!(key, "name" | "version" | "type" | "author" | "license")
                && old.get(key).is_some()
            {
                continue;
            }
            let current = if key == "scripts" {
                data[key]["test"].as_str()
            } else {
                data[key].as_str()
            }
            .unwrap_or_default();
            let value = ask(label, current)?;
            if value.is_empty() {
                continue;
            }
            match key {
                "scripts" => data["scripts"]["test"] = value.into(),
                "keywords" => {
                    data["keywords"] = json!(
                        value
                            .split(|c: char| c.is_whitespace() || c == ',')
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                    )
                }
                "license" if value != "UNLICENSED" && spdx::Expression::parse(&value).is_err() => {
                    return Err("License should be a valid SPDX license expression".into());
                }
                _ => data[key] = value.into(),
            }
        }
        if !modpkg_validate_npm_package_name::validate(data["name"].as_str().unwrap_or_default())
            .valid_for_new_packages
        {
            return Err("Invalid package name".into());
        }
    }
    if data["version"]
        .as_str()
        .and_then(modpkg_node_semver::valid)
        .is_none()
    {
        return Err("Invalid version".into());
    }
    Ok(pkg)
}
