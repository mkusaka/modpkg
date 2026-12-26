//! Dry-run directory subset of npm/cli lib/commands/publish.js.
use modpkg_libnpmpublish::{Options, dry_run};
use serde_json::Map;
use std::path::PathBuf;

pub fn publish(args: &[String], json: bool) -> Result<(), String> {
    if !args.iter().any(|arg| arg == "--dry-run") {
        return Err(
            "ENOTSUP: publishing is disabled. Use mod publish --dry-run for a local preview."
                .into(),
        );
    }
    let selection = super::workspaces::select(args)?;
    let mut opts = Options {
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
            "--ignore-scripts" => opts.ignore_scripts = true,
            "--offline" => (),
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
                }
            }
            s if s.starts_with("--tag=") => opts.tag = Some(s["--tag=".len()..].into()),
            s if s.starts_with("--access=") => opts.access = Some(s["--access=".len()..].into()),
            s if s.starts_with("--registry=") => (),
            s if !s.starts_with('-') && dir.is_none() => dir = Some(s),
            _ => return Err("EUSAGE: mod publish [directory] --dry-run".into()),
        }
    }
    if !preview {
        return Err("ENOTSUP: publishing is disabled".into());
    }
    let use_workspaces =
        dir.is_none_or(|d| d == ".") && selection.targets.iter().any(|(name, _)| name.is_some());
    let targets = if use_workspaces {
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
        let data = match dry_run(root, &opts, &paths) {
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
        if !silent {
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
            println!("+ {}", data.contents["id"].as_str().unwrap_or_default());
        }
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&result).unwrap())
    }
    Ok(())
}
