//! Local --diff specs from npm/cli lib/commands/diff.js.
use modpkg_libnpmdiff::{Options, diff as compare};
pub fn diff(args: &[String]) -> Result<(), String> {
    let mut opts = Options::default();
    let selection = super::workspaces::select(args)?;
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
            "--diff-text" => opts.text = true,
            "--offline" => (),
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
        _ => return Err("EUSAGE: expected one or two --diff options".into()),
    }
    for (_, root) in selection.targets {
        let text = compare(&specs, &root, &opts)?;
        if !text.is_empty() {
            println!("{text}")
        }
    }
    Ok(())
}
