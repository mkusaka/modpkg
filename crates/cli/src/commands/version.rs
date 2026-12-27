//! npm/cli lib/commands/version.js, local package.
use modpkg_libnpmversion::Options;
use modpkg_package_json::PackageJson;
use serde_json::json;

pub fn version(args: &[String], json: bool) -> Result<(), String> {
    let selection = super::workspaces::select(args)?;
    let workspace = selection.workspace_prefix.as_deref();
    let root = workspace.unwrap_or(&selection.targets[0].1);
    let cfg = modpkg_config::Config::load(root).map_err(|e| e.to_string())?;
    let mut options = Options {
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
    let mut save = false;
    let mut requested = None;
    let mut iter = selection.args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--no-git-tag-version" | "--git-tag-version=false" => options.git_tag_version = false,
            "--git-tag-version" | "--git-tag-version=true" => options.git_tag_version = true,
            "--ignore-scripts" | "--ignore-scripts=true" => options.ignore_scripts = true,
            "--no-ignore-scripts" | "--ignore-scripts=false" => options.ignore_scripts = false,
            "--force" | "-f" => options.force = true,
            "--commit-hooks" => options.commit_hooks = true,
            "--sign-git-tag" => options.sign_git_tag = true,
            "--sign-git-commit" => options.sign_git_commit = true,
            "--no-sign-git-tag" => options.sign_git_tag = false,
            "--no-sign-git-commit" => options.sign_git_commit = false,
            "--strict-allow-scripts" | "--strict-allow-scripts=true" => strict = true,
            "--no-strict-allow-scripts" | "--strict-allow-scripts=false" => strict = false,
            "--allow-scripts" => {
                transient_policy = !iter
                    .next()
                    .ok_or("EUSAGE: missing --allow-scripts value")?
                    .is_empty()
            }
            s if s.starts_with("--allow-scripts=") => {
                transient_policy = s.len() > "--allow-scripts=".len()
            }
            "--save" => save = true,
            "--no-save" => save = false,
            "--workspaces-update" => update = true,
            "--no-workspaces-update" | "--workspaces-update=false" => update = false,
            "--allow-same-version" => options.allow_same_version = true,
            "--no-commit-hooks" => options.commit_hooks = false,
            "--preid" | "--tag-version-prefix" | "-m" | "--message" => {
                let value = iter
                    .next()
                    .ok_or_else(|| format!("EUSAGE: expected value for {arg}"))?
                    .clone();
                match arg.as_str() {
                    "--preid" => options.preid = value,
                    "--tag-version-prefix" => options.tag_version_prefix = value,
                    _ => options.message = value,
                }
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
    if let Some(requested) = requested {
        // npm does not commit or tag individual workspace updates.
        if workspace.is_some() {
            if update && strict && !options.ignore_scripts && transient_policy {
                return Err("EALLOWSCRIPTS: --allow-scripts is not allowed in project-scoped installs. Use package.json or .npmrc instead.".into());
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
            if let Ok(pkg) = PackageJson::load(path)
                && let (Some(name), Some(version)) = (
                    pkg.content["name"].as_str(),
                    pkg.content["version"].as_str(),
                )
            {
                result[name] = version.into();
            }
        }
        // Match npm's version report. The npm field is the compatibility
        // target, while mod --version identifies the native executable.
        result["npm"] = super::script_env::NPM_VERSION.into();
        if let Some(versions) = runtime_versions() {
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
