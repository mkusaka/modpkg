//! Port of init-package-json/lib/default-input.js and init-package-json.js.
mod repository;
use modpkg_config::{Config, Source};
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};
use std::{fs, path::Path};

fn setting<'a>(cfg: &'a Config, key: &str) -> Option<&'a str> {
    let dotted = format!("init.{key}");
    let dashed = format!("init-{}", key.replace('.', "-"));
    if cfg.source(&dotted).is_some_and(|s| s != Source::Default)
        && let Some(value) = cfg.get(&dotted).filter(|s| !s.is_empty())
    {
        return Some(value);
    }
    cfg.get(&dashed).filter(|s| !s.is_empty())
}

// @npmcli/config validates a Semver in each layer, then default-input.js
// compares the canonical dotted value with config.defaults["init.version"].
// Explicitly setting the default leaves the dashed version in effect.
fn default_version(cfg: &Config) -> String {
    use Source::{Builtin, Cli, Environment, Global, Project, User};

    const DEFAULT: &str = "1.0.0";
    let version = |key: &str| {
        [Cli, Environment, Project, User, Global, Builtin]
            .into_iter()
            .filter_map(|source| cfg.get_all_at(source, key).last())
            .find_map(|raw| modpkg_node_semver::valid(raw))
    };
    version("init.version")
        .filter(|v| v != DEFAULT)
        .or_else(|| version("init-version"))
        .unwrap_or_else(|| DEFAULT.to_owned())
}

// Both URL definitions allow the empty string. nopt.clean removes an
// invalid URL from its own layer, exposing the next inherited value.
fn default_author_url(cfg: &Config) -> Option<String> {
    use Source::{Builtin, Cli, Environment, Global, Project, User};

    let url = |key: &str| {
        [Cli, Environment, Project, User, Global, Builtin]
            .into_iter()
            .find_map(|source| {
                let raw = cfg.get_all_at(source, key).last()?;
                // The CLI already validates options before calling init.
                // A native caller may supply a pre-bound literal instead.
                if raw.is_empty() || source == Cli {
                    return Some(raw.clone());
                }
                url::Url::parse(raw).ok().map(|url| url.to_string())
            })
            .filter(|value| !value.is_empty())
    };
    url("init.author.url").or_else(|| url("init-author-url"))
}

fn entry_names(dir: &Path) -> Vec<String> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    files.sort_unstable();
    files
}

// The upstream defaults use JavaScript's logical OR for manifest fields.
fn missing_default(value: &Value) -> bool {
    matches!(value, Value::Null | Value::Bool(false)) || value == "" || value.as_f64() == Some(0.0)
}

// The prompt and the final manifest both use the short author string.
// normalizeData parses it back into a person object between those steps.
fn stringify_author(pkg: &mut Value) -> Result<(), String> {
    use modpkg_package_json::field_label;
    let person = &pkg["author"];
    if person.is_string() || missing_default(person) {
        return Ok(());
    }
    let field = |key: &str| person.get(key).filter(|value| !missing_default(value));
    // default-input.js interpolates name unconditionally. Alias selection
    // for email and URL happens before coercion, so even [] wins over mail.
    let mut author = match person.get("name") {
        None => "undefined".to_owned(),
        Some(Value::Null) => "null".to_owned(),
        Some(name) => field_label(name)?.into_owned(),
    };
    if let Some(email) = field("email").or_else(|| field("mail")) {
        author.push_str(&format!(" <{}>", field_label(email)?));
    }
    if let Some(url) = field("url").or_else(|| field("web")) {
        author.push_str(&format!(" ({})", field_label(url)?));
    }
    pkg["author"] = author.into();
    Ok(())
}

// ECMAScript \s includes BOM and excludes NEXT LINE.
fn input_whitespace(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

const NO_TEST: &str = "echo \"Error: no test specified\" && exit 1";

fn default_input(dir: &Path, cfg: &Config, pkg: &mut Value) -> Result<(), String> {
    let basename = dir
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid package directory")?;
    // default-input.js calls replace on package.name || basename.
    // A truthy non-string must fail before init can rewrite the manifest.
    let raw = if missing_default(&pkg["name"]) {
        basename
    } else {
        pkg["name"]
            .as_str()
            .ok_or("rawName.replace is not a function")?
    };
    let name = raw.strip_prefix("node-").unwrap_or(raw);
    let name = name
        .strip_suffix(".js")
        .or_else(|| name.strip_suffix("-js"))
        .unwrap_or(name);
    // getName replaces each whitespace run, including runs exposed at the
    // edges by removing node- and .js. Do not trim the suggested name.
    let mut suggestion = String::with_capacity(name.len());
    let mut in_space = false;
    for c in name.chars() {
        let space = input_whitespace(c);
        if !space || !in_space {
            suggestion.push(if space { '-' } else { c });
        }
        in_space = space;
    }
    let mut name = suggestion.to_lowercase();
    if let Some(scope) = cfg.get("scope").filter(|s| !s.is_empty()) {
        // getName replaces an existing package scope only when npa
        // recognizes one. A path-like input must not lose its parent.
        let spec = modpkg_npm_package_arg::npa(&name, dir).ok();
        let leaf = spec
            .as_ref()
            .filter(|s| s.scope.is_some())
            .and_then(|s| s.name.as_deref())
            .and_then(|s| s.split_once('/'))
            .map_or(name.as_str(), |(_, leaf)| leaf);
        let scope = scope.strip_prefix('@').unwrap_or(scope);
        name = format!("@{scope}/{leaf}");
    }
    pkg["name"] = name.into();
    if pkg.get("version").is_none() {
        pkg["version"] = default_version(cfg).into();
    }
    if missing_default(&pkg["description"]) {
        pkg["description"] = "".into();
    }
    // default-input.js uses readdir names for both fields, without stat calls.
    let files = entry_names(dir);
    if missing_default(&pkg["main"]) {
        let main = ["index.js", "main.js", &format!("{basename}.js")]
            .into_iter()
            .find(|candidate| files.iter().any(|s| s == candidate))
            .map(str::to_owned)
            .or_else(|| files.iter().find(|s| s.ends_with(".js")).cloned())
            .unwrap_or_else(|| "index.js".into());
        pkg["main"] = main.into();
    }
    if pkg["bin"].is_null()
        && !dir.join("bin").is_symlink()
        && let Some(bin) = entry_names(&dir.join("bin"))
            .into_iter()
            .find(|name| name.ends_with(".js"))
    {
        // Normalize the shorthand only once the prompt has chosen a name.
        pkg["bin"] = format!("bin/{bin}").into();
    }
    // A plural match replaces its singular predecessor without moving the key.
    let mut directories = serde_json::Map::new();
    for entry in files {
        let key = match entry.as_str() {
            "doc" | "docs" => "doc",
            "example" | "examples" => "example",
            "lib" => "lib",
            "man" => "man",
            "test" | "tests" => "test",
            _ => continue,
        };
        directories.insert(key.to_owned(), entry.into());
    }
    if !directories.is_empty() {
        pkg["directories"] = Value::Object(directories);
    }
    if pkg["scripts"].is_null() {
        // Like the bin suggestion, match readdir names without stat or
        // case folding, even on a case-insensitive filesystem.
        let command = fs::read_dir(dir.join("node_modules"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| match entry.file_name().to_str()? {
                "mocha" => Some((3, "mocha")),
                "expresso" => Some((2, "expresso test")),
                "tap" => Some((1, "tap test/*.js")),
                _ => None,
            })
            .max_by_key(|&(priority, _)| priority)
            .map_or(NO_TEST, |(_, command)| command);
        pkg["scripts"] = json!({"test":command});
    }
    if missing_default(&pkg["repository"]) {
        // default-input.js emits an empty answer here. normalizeData can
        // fill this slot from repositories before empty fields are removed.
        pkg["repository"] = repository::origin(dir)?.unwrap_or_default().into();
    }
    if missing_default(&pkg["keywords"]) {
        pkg["keywords"] = json!([])
    }
    // Choose the source before formatting. A person object with an empty
    // name suppresses the configured fallback even when it renders as "".
    if missing_default(&pkg["author"])
        && let Some(author) = setting(cfg, "author.name")
    {
        let mut value = author.to_owned();
        if let Some(email) = setting(cfg, "author.email") {
            value.push_str(&format!(" <{email}>"))
        }
        if let Some(url) = default_author_url(cfg) {
            value.push_str(&format!(" ({url})"));
        }
        pkg["author"] = value.into();
    }
    stringify_author(pkg)?;
    if missing_default(&pkg["license"])
        && let Some(license) = setting(cfg, "license").filter(|s| !s.is_empty())
    {
        pkg["license"] = license.into()
    }
    if missing_default(&pkg["type"]) {
        pkg["type"] = setting(cfg, "type").unwrap_or("commonjs").into()
    }
    // npm tests private against undefined, preserving explicit null and false.
    let source = cfg.source("init-private");
    if pkg.get("private").is_none() && source.is_some_and(|s| s != Source::Default) {
        // default-input.js checks isDefault on the dashed option even
        // when getConfig found a truthy dotted value in the same project.
        let dotted = cfg.source("init.private").and_then(|source| {
            let layers = cfg.display_layers();
            layers.get(&source)?.get("init.private").cloned()
        });
        pkg["private"] = dotted
            .filter(|value| !missing_default(value))
            .unwrap_or_else(|| Value::Bool(cfg.get("init-private") == Some("true")));
    }
    Ok(())
}

pub fn prepare(
    dir: &Path,
    cfg: &Config,
    interactive: bool,
    ask: impl FnMut(&str, &str) -> Result<String, String>,
) -> Result<PackageJson, String> {
    prepare_with_feedback(dir, cfg, interactive, ask, |_| {})
}

/// Report promzard validation failures before repeating the current prompt.
/// The caller owns terminal formatting and output.
pub fn prepare_with_feedback(
    dir: &Path,
    cfg: &Config,
    interactive: bool,
    mut ask: impl FnMut(&str, &str) -> Result<String, String>,
    mut report: impl FnMut(&str),
) -> Result<PackageJson, String> {
    let mut pkg = load(dir)?;
    let old = interactive.then(|| pkg.content.clone());
    let data = &mut pkg.content;
    default_input(dir, cfg, data)?;
    if let Some(old) = old {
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
                && !missing_default(&old[key])
            {
                continue;
            }
            let option;
            let current = if key == "scripts" {
                // The fallback runs on a blank answer; only a detected
                // framework supplies a visible prompt default.
                data[key]["test"].as_str().filter(|cmd| *cmd != NO_TEST)
            } else if matches!(key, "license" | "type") {
                // promzard treats an object argument as prompt options,
                // not a string representation of the original field.
                let default = &data[key]["default"];
                if missing_default(default) {
                    data[key].as_str()
                } else if default.is_string() || default.is_number() {
                    option = modpkg_package_json::field_label(default)?;
                    Some(option.as_ref())
                } else {
                    return Err("default value must be string or number".into());
                }
            } else {
                data[key].as_str()
            }
            .unwrap_or_default();
            let value = loop {
                let mut answer = ask(label, current)?;
                // read substitutes the default before promzard validates it.
                if answer.is_empty() {
                    answer.push_str(current);
                }
                if answer.is_empty() && key != "name" {
                    break answer;
                }
                match key {
                    "name" => {
                        let mut result = modpkg_validate_npm_package_name::validate(&answer);
                        if result.valid_for_new_packages {
                            break answer;
                        }
                        result.errors.extend(result.warnings);
                        report(&format!("Sorry, {}.", result.errors.join(" and ")));
                    }
                    "version" if modpkg_node_semver::valid(&answer).is_none() => {
                        report(&format!("Invalid version: \"{answer}\""));
                    }
                    "license" if !PackageJson::valid_license(&answer) => {
                        report("License should be a valid SPDX license expression");
                    }
                    _ => break answer,
                }
            };
            // With no string default the type transform keeps the blank
            // answer and init removes an unanswered license at finalization.
            if value.is_empty() && !matches!(key, "license" | "type") {
                // The keywords transform returns undefined for a blank
                // answer. Only --yes supplies the empty-string default.
                if key == "keywords" {
                    if let Some(original) = old.get(key) {
                        data[key].clone_from(original);
                    } else {
                        data.as_object_mut().unwrap().shift_remove(key);
                    }
                }
                continue;
            }
            match key {
                "scripts" => data["scripts"]["test"] = value.into(),
                "keywords" => {
                    data["keywords"] = json!(
                        value
                            .split(|c| input_whitespace(c) || c == ',')
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                    )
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
    finalize(dir, pkg)
}

fn load(dir: &Path) -> Result<PackageJson, String> {
    let file = dir.join("package.json");
    if file.is_symlink() {
        return Err("Refusing to update a symlinked manifest".into());
    }
    let mut pkg = if file.try_exists().map_err(|e| e.to_string())? {
        PackageJson::load_for_normalize(dir)?
    } else {
        PackageJson::create(dir)
    };
    pkg.normalize()?;
    // init-package-json drops invalid versions before the prompt provider
    // sees the manifest. Replacing one in place would change preview order.
    if pkg.content["version"]
        .as_str()
        .and_then(modpkg_node_semver::valid)
        .is_none()
    {
        pkg.content
            .as_object_mut()
            .ok_or("Expected a package object")?
            .shift_remove("version");
    }
    Ok(pkg)
}

/// A native input provider receives the directory basename and current
/// manifest. Only non-null answers replace existing properties. Config values
/// are supplied explicitly by the caller and never copied from the environment.
pub fn prepare_with_input(
    dir: &Path,
    input: impl FnOnce(&str, &Value) -> Result<Value, String>,
) -> Result<PackageJson, String> {
    let mut pkg = load(dir)?;
    let basename = dir
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or("Invalid package directory")?;
    let answers = input(basename, &pkg.content)?;
    for (key, value) in answers.as_object().ok_or("Expected a package object")? {
        if !value.is_null() {
            pkg.content[key] = value.clone();
        }
    }
    for field in ["author", "license"] {
        if answers[field].is_null() {
            pkg.content
                .as_object_mut()
                .ok_or("Expected a package object")?
                .shift_remove(field);
        }
    }
    let mut pkg = finalize(dir, pkg)?;
    // init-package-json restores pzData.description after normalization
    // only if neither the manifest nor the README supplied a description.
    if missing_default(&pkg.content["description"]) {
        if let Some(answer) = answers.get("description") {
            pkg.content["description"] = answer.clone();
        } else if let Some(fields) = pkg.content.as_object_mut() {
            fields.shift_remove("description");
        }
    }
    Ok(pkg)
}

// init-package-json's extras run normalizeData before optional dependency
// deduplication. The prompt and infer_init_metadata already handled name,
// version, description, keywords and people. Move only the remaining fields
// through the shared normalizer, retaining existing manifest key positions.
fn normalize_metadata(dir: &Path, data: &mut Value) -> Result<(), String> {
    const FIELDS: [&str; 12] = [
        "repositories",
        "repository",
        "modules",
        "files",
        "man",
        "bugs",
        "bundledDependencies",
        "bundleDependencies",
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "homepage",
    ];
    let fields = data.as_object_mut().ok_or("Expected a package object")?;
    let mut partial = PackageJson::create(dir);
    for key in FIELDS {
        if let Some(value) = fields.get_mut(key) {
            partial.content[key] = value.take();
        }
    }
    partial.normalize_steps(&["normalizeData"], None)?;
    for key in FIELDS {
        if let Some(value) = partial.content.get_mut(key) {
            fields.insert(key.into(), value.take());
        } else {
            fields.shift_remove(key);
        }
    }
    Ok(())
}

fn finalize(dir: &Path, mut pkg: PackageJson) -> Result<PackageJson, String> {
    // normalizeData also cleans names and loose versions returned by
    // custom input providers. Prompt validation remains strict.
    pkg.normalize_steps(&["fixNameField", "fixVersionField"], None)?;
    pkg.normalize_steps(&["bundleDependencies", "scriptpath", "bin"], None)?;
    pkg.infer_init_metadata(dir)?;
    let data = &mut pkg.content;
    stringify_author(data)?;
    normalize_metadata(dir, data)?;
    let obj = data.as_object_mut().unwrap();
    for field in ["_id", "gitHead", "readme", "readmeFilename"] {
        obj.shift_remove(field);
    }
    for field in ["author", "license", "repository"] {
        if obj.get(field).is_some_and(missing_default) {
            obj.shift_remove(field);
        }
    }
    let optional = obj
        .get("optionalDependencies")
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    if let Some(deps) = obj.get_mut("dependencies").and_then(Value::as_object_mut) {
        for name in optional {
            deps.shift_remove(&name);
        }
        if deps.is_empty() {
            obj.shift_remove("dependencies");
        }
    }
    Ok(pkg)
}

/// Confirm and persist a prepared manifest. A declined prompt leaves the
/// project untouched, including when there was already a package.json.
pub fn finish(
    mut pkg: PackageJson,
    yes: bool,
    silent: bool,
    mut ask: impl FnMut(&str, &str) -> Result<String, String>,
    mut out: impl std::io::Write,
) -> Result<Option<Value>, String> {
    let preview = pkg.render_with_format("  ", "\n")?;
    let msg = format!("{}:\n\n{preview}\n", pkg.filename.display());
    if !yes {
        writeln!(out, "About to write to {msg}").map_err(|e| e.to_string())?;
        out.flush().map_err(|e| e.to_string())?;
        let response = ask("Is this OK?", "yes")?;
        if !response.is_empty() && !response.to_ascii_lowercase().starts_with('y') {
            writeln!(out, "Aborted.").map_err(|e| e.to_string())?;
            return Ok(None);
        }
    }
    if yes { pkg.save() } else { pkg.save_sorted() }.map_err(|e| e.to_string())?;
    if yes && !silent {
        writeln!(out, "Wrote to {msg}").map_err(|e| e.to_string())?;
    }
    Ok(Some(pkg.content))
}
