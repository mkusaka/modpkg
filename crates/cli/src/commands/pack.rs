//! Local directory subset of npm/cli lib/commands/pack.js.
use modpkg_libnpmpack::{Options, Package};
use modpkg_npm_package_arg::{Kind, npa};
use serde_json::Map;
use std::path::Path;

pub fn pack(args: &[String], json: bool) -> Result<(), String> {
    let config =
        modpkg_config::Config::load(Path::new(".")).map_err(|_| "Invalid pack configuration")?;
    let mut options = Options {
        workspace_prefix: None,
        global_ignore_file: config
            .get("global-ignore-file")
            .filter(|v| !v.is_empty())
            .map(Into::into),
        destination: ".".into(),
        dry_run: false,
        ignore_scripts: config.get("ignore-scripts") == Some("true"),
        foreground: !json,
    };
    let selection = super::workspaces::select(args)?;
    let mut iter = selection.args.iter();
    let mut roots = Vec::new();
    while let Some(arg) = iter.next() {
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
            "--ignore-scripts" => options.ignore_scripts = true,
            "--dry-run" => options.dry_run = true,
            "--foreground-scripts" => options.foreground = true,
            "--no-foreground-scripts" => options.foreground = false,
            "--pack-destination" => {
                options.destination = iter
                    .next()
                    .ok_or("EUSAGE: missing pack destination")?
                    .into()
            }
            s if s.starts_with("--pack-destination=") => {
                options.destination = s["--pack-destination=".len()..].into()
            }
            s if s.starts_with('-') => return Err(format!("EUSAGE: unsupported pack option: {s}")),
            s => roots.push(s),
        }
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
    if selection.targets.iter().any(|(name, _)| name.is_some()) {
        if roots.contains(&".") {
            options.workspace_prefix = selection.workspace_prefix;
            roots.retain(|p| *p != ".");
            for (_, path) in selection.targets {
                let package = Package::load(&path).map_err(|e| e.to_string())?;
                workspace_paths.push(package.root.clone());
                packages.push(package);
            }
        } else {
            eprintln!("mod warn Ignoring workspaces for specified packages");
        }
    }
    for root in roots {
        let spec = npa(root, Path::new(".")).map_err(|e| e.to_string())?;
        if spec.kind != Kind::Directory {
            return Err("ENOTSUP: pack expects a local directory".into());
        }
        packages.push(
            Package::load(Path::new(
                &spec.fetch_spec.ok_or("EUSAGE: missing directory")?,
            ))
            .map_err(|e| e.to_string())?,
        );
    }
    let mut results = Map::new();
    let mut filenames = vec![];
    for package in packages {
        let data = package
            .pack_workspaces(&options, &workspace_paths)
            .map_err(|e| e.to_string())?;
        filenames.push(package.filename());
        results.insert(package.name, data);
    }
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&results).map_err(|e| e.to_string())?
        );
    } else {
        for name in filenames {
            println!("{name}");
        }
    }
    Ok(())
}
