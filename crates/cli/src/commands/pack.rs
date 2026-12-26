//! Directory, tarball and registry subset of npm/cli lib/commands/pack.js.
use modpkg_libnpmpack::{Options, Package};
use modpkg_npm_package_arg::{Kind, npa};
use serde_json::{Map, Value};
use std::io::Write;
use std::path::Path;

enum Source {
    Directory(Package),
    Tarball { bytes: Vec<u8>, contents: Value },
}

fn tarball(bytes: Vec<u8>, expected: Option<&Value>) -> Result<Source, String> {
    let contents = modpkg_libnpmpack::inspect(&bytes).map_err(|e| format!("ETAR: {e}"))?;
    if let Some(expected) = expected
        && (expected["name"] != contents["name"] || expected["version"] != contents["version"])
    {
        return Err(
            "EMANIFESTMISMATCH: downloaded tarball does not match registry metadata".into(),
        );
    }
    Ok(Source::Tarball { bytes, contents })
}

pub fn pack(args: &[String], json: bool) -> Result<(), String> {
    let mut registry_args = vec![];
    let mut options = Options {
        workspace_prefix: None,
        global_ignore_file: None,
        destination: ".".into(),
        dry_run: false,
        ignore_scripts: false,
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
            "--registry"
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
    let (config, _) = super::config::parse_options(&registry_args)?;
    options.dry_run |= config.get("dry-run") == Some("true");
    options.ignore_scripts |= config.get("ignore-scripts") == Some("true");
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
    if selection.targets.iter().any(|(name, _)| name.is_some()) {
        if roots.contains(&".") {
            options.workspace_prefix = selection.workspace_prefix;
            roots.retain(|p| *p != ".");
            for (_, path) in selection.targets {
                let package = Package::load(&path).map_err(|e| e.to_string())?;
                workspace_paths.push(package.root.clone());
                packages.push(Source::Directory(package));
            }
        } else {
            eprintln!("mod warn Ignoring workspaces for specified packages");
        }
    }
    for root in roots {
        let spec = npa(root, Path::new(".")).map_err(|e| e.to_string())?;
        let package = match spec.kind {
            Kind::Directory => Source::Directory(
                Package::load(Path::new(
                    &spec.fetch_spec.ok_or("EUSAGE: missing directory")?,
                ))
                .map_err(|e| e.to_string())?,
            ),
            Kind::File => {
                let path = spec.fetch_spec.ok_or("EUSAGE: missing tarball path")?;
                if !std::fs::symlink_metadata(&path)
                    .map_err(|e| e.to_string())?
                    .is_file()
                {
                    return Err("Expected regular tarball file".into());
                }
                tarball(std::fs::read(path).map_err(|e| e.to_string())?, None)?
            }
            Kind::Range | Kind::Version | Kind::Tag => {
                let name = spec.name.ok_or("EUSAGE: expected registry package name")?;
                let manifest = modpkg_pacote::registry::manifest(&config, &name, &spec.raw_spec)?;
                let url = manifest["resolved"].as_str().ok_or("Missing tarball URL")?;
                let sri = manifest["integrity"].as_str().ok_or("Missing integrity")?;
                modpkg_npm_registry_fetch::validate_remote_url(url).map_err(|e| e.to_string())?;
                let bytes = modpkg_pacote::tarball_with_config(url, sri, &config)
                    .map_err(|e| e.to_string())?;
                tarball(bytes, Some(&manifest))?
            }
            _ => {
                return Err(
                    "ENOTSUP: expected a local directory, tarball or registry package".into(),
                );
            }
        };
        packages.push(package);
    }
    let mut results = Map::new();
    let mut filenames = vec![];
    for package in packages {
        let data = match package {
            Source::Directory(package) => package
                .pack_workspaces(&options, &workspace_paths)
                .map_err(|e| e.to_string())?,
            Source::Tarball { bytes, contents } => {
                if !options.dry_run {
                    let filename = contents["filename"]
                        .as_str()
                        .ok_or("Invalid tarball filename")?;
                    let mut file = tempfile::NamedTempFile::new_in(&options.destination)
                        .map_err(|e| e.to_string())?;
                    file.write_all(&bytes).map_err(|e| e.to_string())?;
                    file.persist(options.destination.join(filename))
                        .map_err(|e| e.to_string())?;
                }
                contents
            }
        };
        filenames.push(
            data["filename"]
                .as_str()
                .ok_or("Invalid package filename")?
                .to_owned(),
        );
        results.insert(
            data["name"]
                .as_str()
                .ok_or("Invalid package name")?
                .to_owned(),
            data,
        );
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
