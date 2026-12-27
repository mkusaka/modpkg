//! Local directory and tarball subset of npm/cli lib/commands/publish.js.
use modpkg_libnpmpublish::Options;
use serde_json::Map;
use std::path::PathBuf;

pub fn publish(args: &[String], json: bool) -> Result<(), String> {
    execute(args, json, false)
}

pub(super) fn execute(args: &[String], json: bool, stage: bool) -> Result<(), String> {
    let mut registry = None;
    let mut cli = std::collections::BTreeMap::new();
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
            "--dry-run" | "--dry-run=true" => preview = true,
            "--otp" if !stage => {
                let otp = iter
                    .next()
                    .filter(|v| !v.starts_with('-') && !v.is_empty())
                    .ok_or("EUSAGE: missing OTP")?;
                cli.insert("otp".into(), otp.clone());
            }
            s if !stage && s.starts_with("--otp=") && s.len() > 6 => {
                cli.insert("otp".into(), s[6..].into());
            }
            "--global-ignore-file" => {
                opts.global_ignore_file = Some(
                    iter.next()
                        .filter(|v| !v.starts_with('-'))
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
    if let Some(value) = &registry {
        cli.insert("registry".into(), value.clone());
    }
    let config = modpkg_config::Config::load_with_cli(std::path::Path::new("."), &cli)
        .map_err(|_| "Invalid publish configuration")?;
    if opts.global_ignore_file.is_none() {
        opts.global_ignore_file = config
            .get("global-ignore-file")
            .filter(|v| !v.is_empty())
            .map(Into::into);
    }
    opts.default_tag = config.get("tag").map(String::from);
    opts.default_access = config
        .get("access")
        .filter(|v| !matches!(*v, "" | "null"))
        .map(String::from);
    silent |= config.get("loglevel") == Some("silent");
    opts.ignore_scripts |= config.get("ignore-scripts") == Some("true");
    match config.get("dry-run") {
        Some("true") => preview = true,
        Some("false") | None => (),
        _ => return Err("EUSAGE: invalid dry-run setting".into()),
    }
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
        .map(|(_, path)| {
            if path.is_symlink() && path.is_file() {
                return Err("Refusing a symlinked archive".to_owned());
            }
            path.canonicalize().map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    if upload.is_some() {
        // Record the local Node runtime only when available. Publishing
        // remains native and does not require an npm installation.
        opts.node_version = std::process::Command::new("node")
            .env_remove("NODE_OPTIONS")
            .arg("--version")
            .output()
            .ok()
            .filter(|out| out.status.success())
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .and_then(|s| modpkg_node_semver::clean(s.trim()));
        opts.npm_version = Some(env!("CARGO_PKG_VERSION").into());
    }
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
