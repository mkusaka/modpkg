//! Local and global rebuild command. Script decisions belong to Arborist.
use crate::utils::resolve_allow_scripts::{Mode, policy};
use modpkg_config::{Config, Source};
use modpkg_npm_package_arg::{Kind, npa};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

fn global_settings(flags: &[String]) -> Result<(Config, PathBuf), String> {
    let mut cli = BTreeMap::from([("global".into(), "true".to_string())]);
    let mut iter = flags.iter();
    while let Some(arg) = iter.next() {
        let arg = if arg == "-f" { "--force" } else { arg.as_str() };
        let (key, value) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        let key = key
            .strip_prefix("--")
            .ok_or("EUSAGE: invalid global rebuild option")?;
        let (key, value) = match key {
            "prefix" | "script-shell" | "allow-scripts" | "node-gyp" | "omit" | "include" => (
                key,
                value
                    .or_else(|| iter.next().map(String::as_str))
                    .filter(|v| !v.is_empty())
                    .ok_or("EUSAGE: missing value")?,
            ),
            "no-bin-links" if value.is_none() => ("bin-links", "false"),
            "offline"
            | "force"
            | "ignore-scripts"
            | "foreground-scripts"
            | "strict-allow-scripts"
            | "dangerously-allow-all-scripts"
                if matches!(value, None | Some("true" | "false")) =>
            {
                (key, value.unwrap_or("true"))
            }
            _ => return Err("EUSAGE: unsupported global rebuild option".into()),
        };
        cli.insert(key.to_string(), value.to_owned());
    }
    // Load with global already set, so project-local settings cannot affect a global rebuild.
    let cfg = Config::load_with_cli(Path::new("."), &cli).map_err(|e| e.to_string())?;
    let prefix = Path::new(cfg.get("prefix").ok_or("Missing global prefix")?);
    let root = if cfg!(windows) {
        prefix.to_path_buf()
    } else {
        prefix.join("lib")
    };
    if !prefix.is_absolute()
        || prefix.is_symlink()
        || root.is_symlink()
        || root.join("node_modules").is_symlink()
        || cfg.interpolated("prefix")
    {
        return Err("EINVALIDLOCATION: expected a local global prefix".into());
    }
    Ok((cfg, root))
}

pub fn rebuild(args: &[String], json: bool) -> Result<(), String> {
    let global = args
        .iter()
        .any(|arg| matches!(arg.as_str(), "-g" | "--global" | "--location=global"));
    let mut names = Vec::new();
    let mut include_root = false;
    let mut filtered = false;
    let normalized = if global {
        args.to_owned()
    } else {
        let selection = super::workspaces::select_implicit(args)?;
        filtered = !super::workspaces::enabled(args);
        if let Some(root) = &selection.workspace_prefix {
            std::env::set_current_dir(root).map_err(|e| e.to_string())?;
            filtered = true;
            for (name, path) in selection.targets {
                if path == *root {
                    include_root = true;
                } else if let Some(name) = name {
                    names.push(name);
                }
            }
        }
        selection.args
    };
    let mut flags = Vec::new();
    let mut specs = Vec::new();
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut iter = normalized.iter();
    while let Some(arg) = iter.next() {
        if matches!(arg.as_str(), "-g" | "--global" | "--location=global") {
            continue;
        }
        if arg.starts_with('-') {
            flags.push(arg.clone());
            if matches!(
                arg.as_str(),
                "--node-gyp"
                    | "--script-shell"
                    | "--omit"
                    | "--include"
                    | "--prefix"
                    | "--allow-scripts"
            ) {
                flags.push(iter.next().ok_or("EUSAGE: missing option value")?.clone());
            }
            continue;
        }
        let spec = npa(arg, &cwd).map_err(|e| e.to_string())?;
        if !matches!(spec.kind, Kind::Version | Kind::Range | Kind::Directory)
            && spec.raw_spec != "*"
        {
            return Err("EUSAGE: `mod rebuild` only supports SemVer version/range specifiers or directories".into());
        }
        specs.push(spec);
    }
    let (cfg, root) = if global {
        global_settings(&flags)?
    } else {
        (super::ci::config(&flags)?, cwd.clone())
    };
    let arb = if global {
        let policy = policy(&cfg, &root, Mode::Global)?;
        let explicit = cfg.source("dangerously-allow-all-scripts") == Some(Source::Cli)
            && cfg.get("dangerously-allow-all-scripts") == Some("true");
        let env = super::script_env::script_env(&cfg, &root, "rebuild");
        modpkg_arborist::Arborist::new(&root)
            .with_allow_all_scripts(explicit)
            .with_global_scripts()
            .with_script_policy(policy)
            .with_script_options(
                env,
                cfg.get("script-shell").map(Into::into),
                cfg.get("foreground-scripts") == Some("true"),
            )
    } else {
        super::ci::script_arborist(&cfg, "rebuild")?
    };
    let options = super::ci::options(&cfg, false);
    let selected = |node: &modpkg_arborist::Node, bundled: bool| {
        specs.is_empty()
            || !bundled
                && specs.iter().any(|spec| {
                    if spec.kind == Kind::Directory {
                        return spec
                            .fetch_spec
                            .as_deref()
                            .is_some_and(|path| Path::new(path) == root.join(&node.location));
                    }
                    spec.name.as_deref() == Some(&node.name)
                        && (matches!(spec.raw_spec.as_str(), "" | "*")
                            || node.version.as_deref().is_some_and(|version| {
                                modpkg_node_semver::satisfies(version, &spec.raw_spec)
                            }))
                })
    };
    let report = if global {
        let force = cfg.source("force") == Some(Source::Cli) && cfg.get("force") == Some("true");
        arb.rebuild_global_filtered_with_force(options, force, selected)
    } else if filtered && specs.is_empty() {
        let members: Vec<_> = names.iter().map(String::as_str).collect();
        arb.rebuild_workspaces(options, &members, include_root)
    } else {
        arb.rebuild_filtered(options, selected)
    }
    .map_err(|e| e.to_string())?;
    if json {
        println!(
            "{}",
            serde_json::json!({"scripts":report.scripts_run,"linked":report.linked,"unreviewed":report.unreviewed})
        )
    } else {
        if !report.unreviewed.is_empty() {
            let count = report.unreviewed.len();
            let noun = if count == 1 { "package" } else { "packages" };
            let advice = if global {
                let names = report
                    .unreviewed
                    .iter()
                    .filter_map(|loc| loc.rsplit("node_modules/").next())
                    .filter(|name| {
                        modpkg_validate_npm_package_name::validate(name).valid_for_new_packages
                            && name
                                .bytes()
                                .all(|c| c.is_ascii_alphanumeric() || b"@/-_.".contains(&c))
                    })
                    .collect::<std::collections::BTreeSet<_>>();
                if names.is_empty() {
                    "Review global allow-scripts settings.".into()
                } else {
                    format!(
                        "Run `mod config set allow-scripts={}` to allow their scripts.",
                        names.into_iter().collect::<Vec<_>>().join(",")
                    )
                }
            } else {
                "Run `mod install-scripts ls` to review.".into()
            };
            eprintln!(
                "mod warn rebuild {count} {noun} had install scripts blocked because they are not covered by allowScripts. {advice}"
            );
        }
        println!("rebuilt dependencies successfully");
    }
    Ok(())
}
