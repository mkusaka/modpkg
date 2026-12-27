//! Local and named registry --diff specs from npm/cli lib/commands/diff.js.
use modpkg_libnpmdiff::{Options, RegistryTarball, diff_with_registry};
pub fn diff(args: &[String]) -> Result<(), String> {
    let mut opts = Options::default();
    let selection = super::workspaces::select(args)?;
    let mut registry_args = vec![];
    let mut specs = Vec::new();
    let mut no_prefix = false;
    let mut iter = selection.args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--" => {
                opts.files.extend(iter.cloned());
                break;
            }
            "--diff-name-only" => opts.name_only = true,
            "--diff-no-prefix" => no_prefix = true,
            "--diff-ignore-all-space" => opts.ignore_space = true,
            "--diff-text" | "-a" => opts.text = true,
            "--color" | "--color=true" | "--color=always" => opts.color = true,
            "--no-color" | "--color=false" => opts.color = false,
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
                if value.is_empty() {
                    return Err("EUSAGE: missing diff option value".into());
                }
                match key {
                    "--registry"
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
    match specs.len() {
        1 => specs.push(".".into()),
        2 => (),
        3.. => return Err("EUSAGE: Can't use more than two --diff arguments.".into()),
        _ => return Err("EUSAGE: expected one or two --diff options".into()),
    }
    let (config, _) = super::config::parse_options(&registry_args)?;
    for (_, root) in selection.targets {
        let text = diff_with_registry(&specs, &root, &opts, |name, request| {
            let manifest = modpkg_pacote::registry::manifest(&config, name, request)?;
            let url = manifest["resolved"]
                .as_str()
                .ok_or("Missing registry tarball URL")?;
            let sri = manifest["integrity"].as_str().ok_or("Missing integrity")?;
            let version = manifest["version"]
                .as_str()
                .ok_or("Missing version")?
                .to_owned();
            let (_, bytes) =
                super::ci::registry_download(&config, name, url, sri).map_err(|e| e.to_string())?;
            Ok(RegistryTarball { version, bytes })
        })?;
        if !text.is_empty() {
            println!("{text}")
        }
    }
    Ok(())
}
