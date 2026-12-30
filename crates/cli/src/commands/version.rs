//! npm/cli lib/commands/version.js, local package.
mod update_workspaces;
use modpkg_libnpmversion::Options;
use modpkg_package_json::PackageJson;
use serde_json::json;

pub fn version(args: &[String], json: bool, silent: bool) -> Result<(), String> {
    let selection = super::workspaces::select_implicit(args)?;
    let prefix = selection
        .workspace_prefix
        .as_deref()
        .unwrap_or(&selection.targets[0].1);
    let cfg = modpkg_config::Config::load(prefix).map_err(|e| e.to_string())?;
    let selection = selection
        .configured_targets(args, &cfg)?
        .unwrap_or(selection);
    let workspace = selection.workspace_prefix.as_deref();
    let root = workspace.unwrap_or(&selection.targets[0].1);
    let mut options = Options {
        allow_same_version: cfg.get("allow-same-version") == Some("true"),
        sign_git_tag: cfg.get("sign-git-tag") == Some("true"),
        sign_git_commit: cfg.get("sign-git-commit") == Some("true"),
        silent,
        preid: cfg.get("preid").unwrap_or_default().to_owned(),
        ignore_scripts: cfg.get("ignore-scripts") == Some("true"),
        commit_hooks: cfg.get("commit-hooks") != Some("false"),
        tag_version_prefix: cfg.get("tag-version-prefix").unwrap_or("v").to_owned(),
        message: cfg.get("message").unwrap_or("v%s").to_owned(),
        ..Default::default()
    };
    let mut update = cfg.get("workspaces-update") != Some("false");
    let mut strict = cfg.get("strict-allow-scripts") == Some("true");
    let mut transient_policy = matches!(
        cfg.source("allow-scripts"),
        Some(modpkg_config::Source::Cli | modpkg_config::Source::Environment)
    ) && cfg.get("allow-scripts").is_some_and(|v| !v.is_empty());
    let mut save = cfg.get("save") == Some("true")
        && cfg.source("save") != Some(modpkg_config::Source::Default);
    let mut json = json || cfg.get("json") == Some("true");
    let mut requested = None;
    let mut diagnostic_flags = std::collections::BTreeMap::new();
    let mut iter = selection.args.iter().peekable();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            for positional in iter {
                if requested.replace(positional.as_str()).is_some() {
                    return Err("EUSAGE: Usage: mod version [<newversion>]".into());
                }
            }
            break;
        }
        // nopt consumes only a literal boolean after a boolean flag. Preserve
        // the release argument when there is no explicit operand.
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        let positive = !flag.starts_with("--no-");
        let name = flag
            .strip_prefix("--no-")
            .or_else(|| flag.strip_prefix("--"));
        let target = match name {
            Some("git-tag-version") => Some(&mut options.git_tag_version),
            Some("ignore-scripts") => Some(&mut options.ignore_scripts),
            Some("force") => Some(&mut options.force),
            None if flag == "-f" => Some(&mut options.force),
            Some("commit-hooks") => Some(&mut options.commit_hooks),
            Some("sign-git-tag") => Some(&mut options.sign_git_tag),
            Some("sign-git-commit") => Some(&mut options.sign_git_commit),
            Some("strict-allow-scripts") => Some(&mut strict),
            Some("allow-same-version") => Some(&mut options.allow_same_version),
            Some("save") => Some(&mut save),
            Some("workspaces-update") => Some(&mut update),
            Some("json") => Some(&mut json),
            _ => None,
        };
        if let Some(target) = target {
            let value = inline.or_else(|| {
                iter.next_if(|s| matches!(s.as_str(), "true" | "false"))
                    .map(String::as_str)
            });
            *target = match value {
                None | Some("true") => positive,
                Some("false") => !positive,
                Some(_) => return Err(format!("EUSAGE: expected a boolean for {flag}")),
            };
            if name == Some("force") || flag == "-f" {
                diagnostic_flags.insert("force".into(), target.to_string());
            }
            continue;
        }
        match arg.as_str() {
            "--allow-scripts" => {
                transient_policy = !iter
                    .next()
                    .ok_or("EUSAGE: missing --allow-scripts value")?
                    .is_empty()
            }
            s if s.starts_with("--allow-scripts=") => {
                transient_policy = s.len() > "--allow-scripts=".len()
            }
            "--silent" | "-s" => options.silent = true,
            "--preid" | "--script-shell" | "--tag-version-prefix" | "-m" | "--message" => {
                let value = iter
                    .next()
                    .ok_or_else(|| format!("EUSAGE: expected value for {arg}"))?
                    .clone();
                match arg.as_str() {
                    "--preid" => options.preid = value,
                    "--script-shell" => options.script_shell = Some(value.into()),
                    "--tag-version-prefix" => options.tag_version_prefix = value,
                    _ => options.message = value,
                }
            }
            s if s.starts_with("--script-shell=") => {
                options.script_shell = Some(s["--script-shell=".len()..].into())
            }
            s if s.starts_with("--preid=") => options.preid = s["--preid=".len()..].into(),
            s if s.starts_with("--tag-version-prefix=") => {
                options.tag_version_prefix = s["--tag-version-prefix=".len()..].into()
            }
            s if s.starts_with("--message=") => options.message = s["--message=".len()..].into(),
            s if s.starts_with('-') => {
                return Err(format!("EUSAGE: unsupported version option {s}"));
            }
            s if requested.is_none() => requested = Some(s),
            _ => return Err("EUSAGE: Usage: mod version [<newversion>]".into()),
        }
    }
    // npm.js checks the project before listing versions or invoking the
    // release hooks. Keep the Git options independent of npmrc force.
    if options.silent {
        diagnostic_flags.insert("loglevel".into(), "silent".into());
    }
    let overrides;
    let diagnostics = if diagnostic_flags.is_empty() {
        &cfg
    } else {
        overrides = modpkg_config::Config::load_with_cli(root, &diagnostic_flags)
            .map_err(|e| e.to_string())?;
        &overrides
    };
    crate::base_cmd::warn_force(diagnostics);
    super::run_script::engines::check_developer(root, diagnostics)?;
    if let Some(requested) = requested {
        // npm does not commit or tag individual workspace updates.
        if workspace.is_some() {
            if update && strict && !options.ignore_scripts {
                if transient_policy {
                    return Err("EALLOWSCRIPTS: --allow-scripts is not allowed in project-scoped installs. Use package.json or .npmrc instead.".into());
                }
                let review = update_workspaces::Review::prepare(&cfg, root)?;
                review.check(&selection.scope(args))?;
            }
            options.git_tag_version = false;
        }
        let mut changed = vec![];
        for (name, path) in &selection.targets {
            if let Some(name) = name {
                println!("{name}")
            }
            let new = modpkg_libnpmversion::version(path, requested, &options)?;
            println!("{}{new}", options.tag_version_prefix);
            if name.is_some() && path != root && save && update {
                let loc = path
                    .strip_prefix(root)
                    .map_err(|e| e.to_string())?
                    .to_str()
                    .ok_or("Invalid workspace path")?
                    .replace('\\', "/");
                changed.push((loc, new));
            }
        }
        if !changed.is_empty() {
            let path = root.join("package-lock.json");
            if path.is_symlink() {
                return Err("Refusing to update a symlinked lockfile".into());
            }
            if path.try_exists().map_err(|e| e.to_string())? {
                let mut lock = PackageJson::load_file(&path)?;
                let mut dirty = false;
                for (loc, version) in changed {
                    if lock.content["packages"][&loc].is_object() {
                        lock.content["packages"][&loc]["version"] = version.into();
                        dirty = true;
                    }
                }
                if dirty {
                    lock.save().map_err(|e| e.to_string())?;
                }
            }
        }
    } else {
        let mut result = json!({});
        for path in selection
            .targets
            .iter()
            .filter(|(name, _)| name.is_some())
            .map(|(_, path)| path.as_path())
            .chain(std::iter::once(root))
        {
            // Version.list uses JSON.parse on the raw UTF-8 text. In
            // particular a leading BOM causes the root read to be ignored.
            let pkg = if path == root {
                std::fs::read(path.join("package.json"))
                    .ok()
                    .and_then(|data| serde_json::from_str(&String::from_utf8_lossy(&data)).ok())
            } else {
                PackageJson::load(path).ok().map(|pkg| pkg.content)
            };
            if let Some(pkg) = pkg
                && let Some(name) = pkg["name"].as_str()
                && !name.is_empty()
                && name != "__proto__"
                && listed_version(&pkg["version"])
            {
                result[name] = pkg["version"].clone();
            }
        }
        // Match npm's version report. The npm field is the compatibility
        // target, while mod --version identifies the native executable.
        result["npm"] = super::script_env::NPM_VERSION.into();
        if let Some(versions) = runtime_versions() {
            if !silent
                && !matches!(cfg.get("loglevel"), Some("silent" | "error"))
                && let Some(node) = versions.get("node").and_then(|v| v.as_str())
                && let Some(warning) = engine_warning(node)
            {
                eprintln!("mod warn cli {warning}");
            }
            result.as_object_mut().unwrap().extend(versions);
        }
        if json {
            println!("{result:#}");
        } else {
            println!("{}", format_versions(&result));
        }
    }
    Ok(())
}

// Version.list uses the truthiness of the raw value without converting
// it to a string. Assigning __proto__ on the plain result adds no own key.
fn listed_version(version: &serde_json::Value) -> bool {
    use serde_json::Value;
    match version {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::String(value) => !value.is_empty(),
        Value::Number(value) => value.as_f64() != Some(0.0),
        Value::Array(_) | Value::Object(_) => true,
    }
}

// npm/cli lib/cli/entry.js checks the runtime already hosting npm. Only
// check an existing runtime report here. Native startup needs no Node.
fn engine_warning(node: &str) -> Option<String> {
    const SUPPORTED: &str = "^22.22.2 || ^24.15.0 || >=26.0.0";
    let opts = modpkg_node_semver::Options {
        loose: false,
        include_prerelease: true,
    };
    if modpkg_node_semver::satisfies_with(node, SUPPORTED, opts) {
        return None;
    }
    let npm = super::script_env::NPM_VERSION;
    let node = crate::utils::error_message::terminal(node);
    Some(format!(
        "npm v{npm} does not support Node.js {node}. This version of npm supports the following node versions: `{SUPPORTED}`. You can find the latest version at https://nodejs.org/."
    ))
}

fn runtime_versions() -> Option<serde_json::Map<String, serde_json::Value>> {
    let output = std::process::Command::new("node")
        .env_remove("NODE_OPTIONS")
        .args(["--print", "JSON.stringify(process.versions)"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}

fn format_versions(versions: &serde_json::Value) -> String {
    let compact = super::pkg::inspect(versions);
    if compact.chars().count() <= 80 {
        return compact;
    }
    let fields = versions
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, value)| {
            let field = super::pkg::inspect(&json!({(name):value}));
            format!("  {}", &field[2..field.len() - 2])
        })
        .collect::<Vec<_>>();
    format!("{{\n{}\n}}", fields.join(",\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    // npm/cli test/lib/cli/entry.js, using the observed runtime string.
    #[test]
    fn unsupported_node_version() {
        let warning = engine_warning("12.6.0").unwrap();
        assert!(warning.starts_with("npm v12.2.3 does not support Node.js 12.6.0."));
        assert!(warning.contains("^22.22.2 || ^24.15.0 || >=26.0.0"));
        assert!(engine_warning("not-a-version").is_some());
        assert!(engine_warning("22.22.2").is_none());
        assert!(engine_warning("24.15.0").is_none());
        assert!(engine_warning("26.0.0").is_none());
    }

    #[test]
    fn prerelease_node_versions() {
        for (version, supported) in [
            ("v27.0.0-alpha.0.0.0", true),
            ("v28.0.0-alpha.0.0.0", true),
            ("v27.0.0-rc.0", true),
            ("v26.0.0-alpha.0", false),
            ("v23.0.0-alpha.0", false),
        ] {
            let warning = engine_warning(version);
            if supported {
                assert_eq!(warning, None, "{version}");
            } else {
                let message = format!("does not support Node.js {version}.");
                assert!(warning.unwrap().contains(&message));
            }
        }
    }

    #[test]
    fn short_version_output() {
        assert_eq!(
            format_versions(&json!({"test-version-no-args":"3.2.1","npm":"1.0.0","node":"1.0.0"})),
            "{ 'test-version-no-args': '3.2.1', npm: '1.0.0', node: '1.0.0' }"
        );
        assert_eq!(
            format_versions(&json!({"npm":"1.0.0","node":"1.0.0"})),
            "{ npm: '1.0.0', node: '1.0.0' }"
        );
    }
}
