//! Directory, tarball, Git and registry subset of npm/cli lib/commands/pack.js.
pub(super) mod notices;
use crate::utils::exit_handler::ExitHandler;
use modpkg_libnpmpack::{Options, PackReporter, Package, Source};
use modpkg_npm_package_arg::npa;
use std::{io::IsTerminal, path::Path};

pub fn pack(args: &[String], exit: &mut ExitHandler) -> Result<(), String> {
    let mut destination = None;
    let mut dry_run = None;
    let mut ignore_scripts = None;
    let mut foreground = None;
    let mut script_shell = None;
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
        if arg == "--" {
            roots.extend(iter.map(String::as_str));
            break;
        }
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
        let flag = if flag == "-f" { "--force" } else { flag };
        let key = flag
            .strip_prefix("--no-")
            .or_else(|| flag.strip_prefix("--"));
        if let Some(name) = key
            && matches!(
                name,
                "unicode"
                    | "json"
                    | "offline"
                    | "prefer-offline"
                    | "prefer-online"
                    | "strict-npmrc"
                    | "force"
                    | "fund"
                    | "audit"
                    | "progress"
                    | "update-notifier"
            )
        {
            let value =
                super::config::boolean_operand(inline, &mut iter)? != flag.starts_with("--no-");
            registry_args.push(format!("--{name}={value}"));
            continue;
        }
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
            "--script-shell" => {
                script_shell = Some(
                    iter.next()
                        .filter(|s| !s.starts_with("--"))
                        .ok_or("EUSAGE: missing script shell")?
                        .as_str(),
                );
            }
            s if s.starts_with("--script-shell=") => script_shell = inline,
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
            _ if key == Some("color") => {
                if flag == "--color"
                    && (inline == Some("always")
                        || (inline.is_none() && iter.next_if(|s| *s == "always").is_some()))
                {
                    registry_args.push("--color=always".into());
                } else {
                    let enabled = super::config::boolean_operand(inline, &mut iter)?;
                    registry_args.push(format!("--color={}", enabled != flag.starts_with("--no-")));
                }
            }
            "--pack-destination" => {
                destination = Some(
                    iter.next()
                        .ok_or("EUSAGE: missing pack destination")?
                        .as_str(),
                )
            }
            s if s.starts_with("--pack-destination=") => destination = inline,
            "--registry"
            | "--user-agent"
            | "--userconfig"
            | "--globalconfig"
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
            // Unknown bare and inline CLI flags follow the same validation
            // path before opening a source or running preparation scripts.
            s if (s.starts_with("--") && s.contains('='))
                || crate::utils::cmd_list::unknown_option(s).is_some() =>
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
    if let Some(dry) = dry_run {
        registry_args.push(format!("--dry-run={dry}"));
    }
    // nopt maps false to null for a nullable shell, while an explicit
    // empty string still overrides a shell inherited from project config.
    let script_shell = script_shell.map(|s| if s == "false" { "null" } else { s });
    let mut bound = std::collections::BTreeMap::new();
    if let Some(path) = destination {
        bound.insert("pack-destination".into(), path.to_owned());
    }
    let (config, _) = super::config::parse_project_with_options(
        &registry_args,
        super::workspaces::explicit_switch(args),
        foreground,
        script_shell,
        |_| true,
        bound,
    )?;
    exit.configure_output(&config);
    let json = exit.json;
    crate::base_cmd::warn_force(&config);
    if let Some(path) = config.get("pack-destination").filter(|v| !v.is_empty()) {
        options.destination = path.into();
    }
    options.foreground = foreground.unwrap_or(config.get("foreground-scripts") != Some("false"));
    let suppress_warnings = matches!(config.get("loglevel"), Some("silent" | "error"));
    let silent = suppress_warnings || config.get("loglevel") == Some("warn");
    let unicode = config.unicode();
    let color = config.color_for_tty(std::io::stderr().is_terminal());
    let prefix =
        |level: &str, title: &str| modpkg_cli::display::log_prefix("mod", level, title, color);
    let verbose = matches!(config.get("loglevel"), Some("verbose" | "silly"));
    super::config::log_discovery(&config);
    let shell = config.script_shell().map(std::path::PathBuf::from);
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
    let mut packages = Vec::new();
    let mut workspace_paths = Vec::new();
    // Pack.execWorkspaces bypasses workspace discovery for an explicit
    // package list. A dot still asks for the selected workspace roots.
    if roots.contains(&".") {
        if let Some(selection) = super::workspaces::select_for_package(args, &config)? {
            options.workspace_prefix = selection.workspace_prefix;
            roots.retain(|p| *p != ".");
            for (_, path) in selection.targets {
                let package = Package::load(&path).map_err(|e| e.to_string())?;
                workspace_paths.push(package.root.clone());
                packages.push(Source::Directory(package));
            }
        }
    } else if super::workspaces::requested(args, &config)? {
        super::workspaces::report_ignored_packages(&config);
    }
    // --prefix selects config and workspace paths. npm still resolves
    // positional specs, relative output paths and INIT_CWD from the caller.
    if let Some(cwd) = crate::utils::cmd_list::invocation_directory() {
        std::env::set_current_dir(cwd).map_err(|e| e.to_string())?;
    }
    for root in roots {
        let spec = npa(root, Path::new(".")).map_err(super::install::argument_error)?;
        let package = Source::load_spec(&spec, &config, super::ci::registry_download)?;
        packages.push(package);
    }
    // The diagnostic names the output tarball, which requires the selected
    // manifest. Validate the directory before running any local hooks.
    if !options.dry_run
        && let Some(package) = packages.first()
    {
        validate_destination(&mut options, package)?;
    }
    let mut tarballs = Vec::with_capacity(packages.len());
    // JSON buffers the tarball report. Inherited child streams remain
    // independent and can print before the JSON document.
    let seen = std::cell::RefCell::new(std::collections::HashSet::new());
    let run_notice = |line: &str| {
        if verbose || seen.borrow_mut().insert(line.to_owned()) {
            let clean: String = line.chars().filter(|c| !c.is_control()).collect();
            let safe = crate::utils::error_message::redact(&clean);
            eprintln!("{} {safe}", prefix("notice", "run"));
        }
    };
    let warning = |code: &str, message: &str| {
        let clean: String = message.chars().filter(|c| !c.is_control()).collect();
        let safe = crate::utils::error_message::redact(&clean);
        eprintln!("{} {safe}", prefix("warn", code));
    };
    let env = std::cell::OnceCell::new();
    let populate = |target: &mut std::collections::BTreeMap<String, String>| {
        target.clone_from(env.get_or_init(|| {
            let root = config
                .path(modpkg_config::Source::Project)
                .and_then(Path::parent)
                .unwrap_or(Path::new("."));
            super::script_env::script_env_for_selection(
                &config,
                root,
                "pack",
                options.workspace_prefix.is_some(),
            )
        }));
    };
    for package in packages {
        let package = match package {
            Source::Directory(pkg) => {
                Source::Directory(pkg.with_script_context("pack", shell.clone()))
            }
            archive => archive,
        };
        let reporter = PackReporter {
            script_env: Some(&populate),
            script_notice: (options.foreground && !silent).then_some(&run_notice),
            warning: (!suppress_warnings).then_some(&warning),
        };
        tarballs.push(package.pack_with_reporter(&options, &workspace_paths, reporter)?);
    }
    // npm only announces tarballs after all packing and hooks succeed.
    let mut results = Vec::new();
    let mut seen = (!verbose).then(std::collections::HashSet::new);
    for data in tarballs {
        if json {
            let name = data["name"].as_str().ok_or("Invalid package name")?;
            results.push((name.to_owned(), data));
        } else {
            if !silent {
                notices::report_group(&data, unicode, color, &mut seen);
            }
            let filename = data["filename"]
                .as_str()
                .ok_or("Invalid package filename")?;
            println!("{filename}");
        }
    }
    if json {
        let mut display = modpkg_cli::display::Display::new(std::io::stdout(), std::io::stderr());
        display
            .buffer_json(&modpkg_cli::display::keyed_json(results))
            .and_then(|()| display.flush())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn validate_destination(options: &mut Options, package: &Source) -> Result<(), String> {
    use std::io::ErrorKind;
    let kind = match options.destination.canonicalize() {
        Ok(directory) if directory.is_dir() => {
            options.destination = directory;
            return Ok(());
        }
        Ok(_) => ErrorKind::NotADirectory,
        Err(error) => match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => error.kind(),
            _ => return Err(error.to_string()),
        },
    };
    let filename = match package {
        Source::Directory(pkg) => pkg.filename(),
        Source::Tarball { contents, .. } => contents["filename"]
            .as_str()
            .ok_or("Invalid package filename")?
            .to_owned(),
    };
    let path = std::path::absolute(options.destination.join(filename))
        .map_err(|error| error.to_string())?;
    let message = if kind == ErrorKind::NotADirectory {
        "ENOTDIR: not a directory"
    } else {
        "ENOENT: no such file or directory"
    };
    Err(format!("{message}, open '{}'", path.display()))
}
