//! Local directory subset of npm/cli lib/commands/publish.js.
use modpkg_libnpmpublish::Options;
use serde_json::Map;
use std::path::PathBuf;

pub fn publish(args: &[String], json: bool) -> Result<(), String> {
    execute(args, json, false)
}

pub(super) fn execute(args: &[String], json: bool, stage: bool) -> Result<(), String> {
    let mut registry = None;
    let mut offline = false;
    let selection = super::workspaces::select(args)?;
    let mut opts = Options {
        stage,
        foreground: !json,
        ..Default::default()
    };
    let mut dir = None;
    let mut iter = selection.args.iter();
    let mut silent = false;
    let mut preview = false;
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--dry-run" => preview = true,
            "--global-ignore-file" => {
                opts.global_ignore_file = Some(
                    iter.next()
                        .ok_or("EUSAGE: missing global ignore file")?
                        .into(),
                )
            }
            s if s.starts_with("--global-ignore-file=") => {
                opts.global_ignore_file = Some(s["--global-ignore-file=".len()..].into())
            }
            "--ignore-scripts" => opts.ignore_scripts = true,
            "--offline" => offline = true,
            "--force" => opts.force = true,
            "--silent" | "-s" => silent = true,
            "--tag" | "--access" | "--registry" => {
                let value = iter
                    .next()
                    .filter(|v| !v.starts_with('-'))
                    .ok_or_else(|| format!("EUSAGE: expected value for {arg}"))?
                    .clone();
                if arg == "--tag" {
                    opts.tag = Some(value)
                } else if arg == "--access" {
                    opts.access = Some(value)
                } else {
                    registry = Some(value)
                }
            }
            s if s.starts_with("--tag=") => opts.tag = Some(s["--tag=".len()..].into()),
            s if s.starts_with("--access=") => opts.access = Some(s["--access=".len()..].into()),
            s if s.starts_with("--registry=") => {
                registry = Some(s["--registry=".len()..].to_owned())
            }
            s if !s.starts_with('-') && dir.is_none() => dir = Some(s),
            _ => return Err("EUSAGE: mod publish [directory] (--dry-run | --registry url)".into()),
        }
    }
    let config = modpkg_config::Config::load(std::path::Path::new("."))
        .map_err(|_| "Invalid publish configuration")?;
    if opts.global_ignore_file.is_none() {
        opts.global_ignore_file = config
            .get("global-ignore-file")
            .filter(|v| !v.is_empty())
            .map(Into::into);
    }
    opts.ignore_scripts |= config.get("ignore-scripts") == Some("true");
    preview |= config.get("dry-run") == Some("true");
    if !preview {
        if registry.is_none() {
            return Err("ENOTSUP: use --dry-run or specify --registry explicitly".into());
        }
        if offline || opts.force || selection.targets.iter().any(|(name, _)| name.is_some()) {
            return Err("ENOTSUP: offline, forced and workspace uploads are unavailable".into());
        }
    }
    let upload = registry
        .as_deref()
        .filter(|_| !preview)
        .map(|url| (url, &config));
    let use_workspaces =
        dir.is_none_or(|d| d == ".") && selection.targets.iter().any(|(name, _)| name.is_some());
    let targets = if use_workspaces {
        opts.workspace_prefix = selection.workspace_prefix;
        selection.targets
    } else {
        vec![(None, PathBuf::from(dir.unwrap_or(".")))]
    };
    let paths = targets
        .iter()
        .map(|(_, path)| path.canonicalize().map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let mut result = Map::new();
    for ((workspace, _), root) in targets.iter().zip(&paths) {
        let data = match modpkg_libnpmpublish::publish(root, &opts, &paths, upload) {
            Err(e) if workspace.is_some() && e.starts_with("EPRIVATE") => {
                if !silent {
                    eprintln!(
                        "mod warn Skipping private workspace {}",
                        workspace.as_deref().unwrap_or_default()
                    )
                }
                continue;
            }
            out => out?,
        };
        if preview && !silent {
            eprintln!(
                "mod notice Local preview with tag {} and {} access (dry-run)",
                data.tag, data.access
            );
        }
        if json {
            let name = data.contents["name"]
                .as_str()
                .ok_or("Missing package name")?;
            result.insert(name.into(), data.contents);
        } else if !silent {
            let suffix = if stage {
                data.contents["stageId"]
                    .as_str()
                    .map(|id| format!(" (staged with id {id})"))
                    .unwrap_or_else(|| " (staged)".into())
            } else {
                String::new()
            };
            println!(
                "+ {}{suffix}",
                data.contents["id"].as_str().unwrap_or_default()
            );
        }
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&result).unwrap())
    }
    Ok(())
}
