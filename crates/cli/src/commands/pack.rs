//! Directory, tarball, Git and registry subset of npm/cli lib/commands/pack.js.
pub(super) mod notices;
use modpkg_libnpmpack::{Options, Package, Source};
use serde_json::Map;
use std::path::Path;

pub fn pack(args: &[String], json: bool) -> Result<(), String> {
    let mut destination = None;
    let mut dry_run = None;
    let mut ignore_scripts = None;
    let mut foreground = None;
    let mut registry_args = vec![];
    let mut options = Options {
        workspace_prefix: None,
        global_ignore_file: None,
        destination: ".".into(),
        dry_run: false,
        ignore_scripts: false,
        foreground: true,
    };
    let package_args = super::workspaces::package_args(args)?;
    let mut iter = package_args.iter().peekable();
    let mut roots = Vec::new();
    while let Some(arg) = iter.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        // Preserve flag order so a later loglevel can override --silent.
        if inline.is_none()
            && flag.starts_with('-')
            && let ["--loglevel", level] =
                modpkg_cli::npx::npm_shorthand(flag.trim_start_matches('-'))
        {
            registry_args.push(format!("--loglevel={level}"));
            continue;
        }
        let key = flag
            .strip_prefix("--no-")
            .or_else(|| flag.strip_prefix("--"));
        let option = match key {
            Some("ignore-scripts") => Some(&mut ignore_scripts),
            Some("dry-run") => Some(&mut dry_run),
            Some("foreground-scripts") => Some(&mut foreground),
            _ => None,
        };
        if let Some(option) = option {
            let enabled = super::config::boolean_operand(inline, &mut iter)?;
            *option = Some(enabled != flag.starts_with("--no-"));
            continue;
        }
        match arg.as_str() {
            "--global-ignore-file" => {
                options.global_ignore_file = Some(
                    iter.next()
                        .ok_or("EUSAGE: missing global ignore file")?
                        .into(),
                )
            }
            s if s.starts_with("--global-ignore-file=") => {
                options.global_ignore_file = Some(s["--global-ignore-file=".len()..].into())
            }
            "--unicode" | "--no-unicode" => registry_args.push(arg.clone()),
            "--pack-destination" => {
                destination = Some(
                    iter.next()
                        .ok_or("EUSAGE: missing pack destination")?
                        .as_str(),
                )
            }
            s if s.starts_with("--pack-destination=") => destination = inline,
            "--registry"
            | "--loglevel"
            | "--replace-registry-host"
            | "--allow-remote"
            | "--allow-file"
            | "--allow-git"
            | "--allow-directory"
            | "--cache"
            | "--before"
            | "--min-release-age"
            | "--min-release-age-exclude"
            | "--fetch-retries"
            | "--fetch-timeout"
            | "--tag" => {
                registry_args.push(arg.clone());
                registry_args.push(
                    iter.next()
                        .filter(|s| !s.starts_with("--"))
                        .ok_or("EUSAGE: expected option value")?
                        .clone(),
                );
            }
            s if matches!(s, "--offline" | "--prefer-offline" | "--prefer-online")
                || s.starts_with("--") && s.contains('=') =>
            {
                registry_args.push(arg.clone())
            }
            s if s.starts_with('-') => return Err(format!("EUSAGE: unsupported pack option: {s}")),
            s => roots.push(s),
        }
    }
    // Git preparation is checked while loading the source, before pack()
    // sees its directory options. Keep explicit CLI overrides in both paths.
    if let Some(ignore) = ignore_scripts {
        registry_args.push(format!("--ignore-scripts={ignore}"));
    }
    let (config, _) = super::config::parse_options(&registry_args)?;
    if let Some(path) = destination.or_else(|| config.get("pack-destination"))
        && !path.is_empty()
    {
        options.destination = path.into();
    }
    options.foreground = foreground.unwrap_or(config.get("foreground-scripts") != Some("false"));
    let suppress_warnings = matches!(config.get("loglevel"), Some("silent" | "error"));
    let silent = suppress_warnings || config.get("loglevel") == Some("warn");
    let unicode = config.get("unicode").map_or_else(
        || std::env::var("LANG").is_ok_and(|s| s.to_ascii_lowercase().contains("utf")),
        |s| s == "true",
    );
    options.dry_run = dry_run.unwrap_or_else(|| config.get("dry-run") == Some("true"));
    options.ignore_scripts = ignore_scripts.unwrap_or(config.get("ignore-scripts") == Some("true"));
    if options.global_ignore_file.is_none() {
        options.global_ignore_file = config
            .get("global-ignore-file")
            .filter(|v| !v.is_empty())
            .map(Into::into);
    }
    if roots.is_empty() {
        roots.push(".");
    }
    if !options.dry_run {
        options.destination = options
            .destination
            .canonicalize()
            .map_err(|e| e.to_string())?;
    } else if let Ok(path) = options.destination.canonicalize() {
        options.destination = path;
    }
    let mut packages = Vec::new();
    let mut workspace_paths = Vec::new();
    // Pack.execWorkspaces bypasses workspace discovery for an explicit
    // package list. A dot still asks for the selected workspace roots.
    if roots.contains(&".") {
        let selection = super::workspaces::select(args)?;
        let selection = selection
            .configured_targets(args, &config)?
            .unwrap_or(selection);
        if selection.targets.iter().any(|(name, _)| name.is_some()) {
            options.workspace_prefix = selection.workspace_prefix;
            roots.retain(|p| *p != ".");
            for (_, path) in selection.targets {
                let package = Package::load(&path).map_err(|e| e.to_string())?;
                workspace_paths.push(package.root.clone());
                packages.push(Source::Directory(package));
            }
        }
    } else if super::workspaces::requested(args, &config)? && !suppress_warnings {
        eprintln!("mod warn Ignoring workspaces for specified package(s)");
    }
    for root in roots {
        let package = Source::load(root, Path::new("."), &config, super::ci::registry_download)?;
        packages.push(package);
    }
    let mut tarballs = Vec::with_capacity(packages.len());
    // Keep lifecycle announcements on stderr, and keep child output out
    // of the single JSON document emitted on stdout.
    let announce = options.foreground && !silent;
    options.foreground &= !json;
    for mut package in packages {
        if announce && let Source::Directory(pkg) = &mut package {
            pkg.script_notice = Some(|line| {
                let clean: String = line.chars().filter(|c| !c.is_control()).collect();
                let safe = crate::utils::error_message::redact(&clean);
                eprintln!("mod notice run {safe}");
            });
        }
        tarballs.push(package.pack(&options, &workspace_paths)?);
    }
    // npm only announces tarballs after all packing and hooks succeed.
    let mut results = Map::new();
    let mut seen = (!matches!(config.get("loglevel"), Some("verbose" | "silly")))
        .then(std::collections::HashSet::new);
    for data in tarballs {
        if json {
            let name = data["name"].as_str().ok_or("Invalid package name")?;
            results.insert(name.to_owned(), data);
        } else {
            if !silent {
                notices::report_group(&data, unicode, &mut seen);
            }
            let filename = data["filename"]
                .as_str()
                .ok_or("Invalid package filename")?;
            println!("{filename}");
        }
    }
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&results).map_err(|e| e.to_string())?
        );
    }
    Ok(())
}
