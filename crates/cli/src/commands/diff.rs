//! Local and named registry --diff specs from npm/cli lib/commands/diff.js.
use modpkg_config::typed_field::js_space;
use modpkg_libnpmdiff::{Options, RegistryTarball, diff_with_registry};
mod specs;

fn usage(reason: &str) -> String {
    super::help::usage_error("diff", reason)
}

const TOO_MANY: &str = "Can't use more than two --diff arguments.";

pub fn diff(args: &[String]) -> Result<(), String> {
    let mut opts = Options::default();
    let selection = super::workspaces::select_implicit(args)?;
    let mut registry_args = vec![];
    let mut specs = Vec::new();
    let mut no_prefix = false;
    let mut iter = selection.args.iter().peekable();
    while let Some(arg) = iter.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((key, value)) => (key, Some(value)),
            None => (arg.as_str(), None),
        };
        let name = flag.strip_prefix("--");
        let name = name.map(|key| key.strip_prefix("no-").unwrap_or(key));
        if name == Some("force") || flag == "-f" {
            let value = super::config::boolean_operand(inline, &mut iter)?;
            let enabled = value != flag.starts_with("--no-");
            registry_args.push(format!("--force={enabled}"));
            continue;
        }
        // npm 12.2.3 format-diff.js calls shouldPrintPatch(filename)
        // without forwarding options, even when --diff-text is set.
        if matches!(name, Some("all" | "diff-text" | "json" | "silent"))
            || matches!(flag, "-a" | "-s")
        {
            let enabled = super::config::boolean_operand(inline, &mut iter)?;
            if matches!(flag, "--silent" | "-s") && enabled {
                registry_args.push("--loglevel=silent".into());
            }
            continue;
        }
        let switch = match name {
            Some("diff-name-only") => Some(&mut opts.name_only),
            Some("diff-no-prefix") => Some(&mut no_prefix),
            Some("diff-ignore-all-space") => Some(&mut opts.ignore_space),
            _ => None,
        };
        if let Some(target) = switch {
            let enabled = super::config::boolean_operand(inline, &mut iter)?;
            *target = enabled != flag.starts_with("--no-");
            continue;
        }
        match arg.as_str() {
            "--" => {
                opts.files.extend(iter.cloned());
                break;
            }
            "--color" | "--color=true" | "--color=always" => opts.color = true,
            "--no-color" | "--color=false" => opts.color = false,
            "-g" | "--global" | "--global=true" | "--location=global" => {
                registry_args.push("--global".into())
            }
            "--offline" | "--prefer-offline" | "--prefer-online" => registry_args.push(arg.clone()),
            s if s.starts_with('-') => {
                let (key, value) = match s.split_once('=') {
                    Some(pair) => pair,
                    None => (
                        s,
                        iter.next()
                            .ok_or("EUSAGE: missing diff option value")?
                            .as_str(),
                    ),
                };
                // nopt trims string flags. libnpmdiff falls back to the default
                // on an empty prefix, even when a previous flag set a value.
                let prefix = |default| match value.trim_matches(js_space) {
                    "" => default,
                    text => text,
                };
                let value = match key {
                    "--diff-src-prefix" => prefix("a/"),
                    "--diff-dst-prefix" => prefix("b/"),
                    "--tag-version-prefix" => prefix("v"),
                    _ => value,
                };
                if value.is_empty() {
                    return Err("EUSAGE: missing diff option value".into());
                }
                match key {
                    "--prefix"
                    | "--loglevel"
                    | "--registry"
                    | "--cache"
                    | "--before"
                    | "--min-release-age"
                    | "--min-release-age-exclude"
                    | "--replace-registry-host"
                    | "--fetch-retries"
                    | "--fetch-timeout"
                    | "--tag"
                    | "--allow-remote"
                    | "--prefer-offline"
                    | "--offline"
                    | "--prefer-online" => registry_args.push(format!("{key}={value}")),
                    "--diff" => specs.push(value.to_owned()),
                    "--diff-unified" => {
                        opts.unified = value
                            .parse()
                            .map_err(|_| "EUSAGE: invalid context line count")?
                    }
                    "--diff-src-prefix" => opts.src_prefix = value.to_owned(),
                    "--diff-dst-prefix" => opts.dst_prefix = value.to_owned(),
                    "--tag-version-prefix" => opts.tag_prefix = value.to_owned(),
                    _ => return Err("EUSAGE: unsupported diff option".into()),
                }
            }
            _ => opts.files.push(arg.clone()),
        }
    }
    if no_prefix {
        opts.src_prefix.clear();
        opts.dst_prefix.clear()
    }
    let (config, _) = super::config::parse_options(&registry_args)?;
    crate::base_cmd::warn_force(&config);
    let owner = selection
        .workspace_prefix
        .as_deref()
        .unwrap_or_else(|| std::path::Path::new("."));
    super::run_script::engines::check_developer(owner, &config)?;
    if specs.len() > 2 {
        return Err(usage(TOO_MANY));
    }
    let selection = selection
        .configured_targets(args, &config)?
        .unwrap_or(selection);
    for (workspace, mut root) in selection.targets {
        if config.get("global") == Some("true") {
            if workspace.is_some() {
                return Err("Workspaces not supported for global packages".into());
            }
            root = std::path::PathBuf::from(config.get("prefix").ok_or("Missing global prefix")?);
            if !cfg!(windows) {
                root.push("lib");
            }
        }
        let pair = specs::retrieve(&specs, &root, config.get("tag").unwrap_or("latest"))?;
        let text = diff_with_registry(&pair, &root, &opts, |name, request| {
            let mut fetcher =
                modpkg_pacote::registry::RegistryFetcher::new(&config, name, request, None)?
                    .with_full_metadata();
            let manifest = fetcher.manifest().map_err(|error| {
                if error.starts_with("E404:") {
                    format!("E404: 404 Not Found - {name}")
                } else {
                    error
                }
            })?;
            let version = manifest["version"]
                .as_str()
                .ok_or("Missing version")?
                .to_owned();
            let bytes = fetcher.tarball()?;
            Ok(RegistryTarball { version, bytes })
        })?;
        if !text.is_empty() {
            println!("{text}")
        }
    }
    Ok(())
}
