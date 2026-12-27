//! Local rebuild command. Script decisions belong to Arborist.
use modpkg_npm_package_arg::{Kind, npa};
use std::path::Path;

pub fn rebuild(args: &[String], json: bool) -> Result<(), String> {
    let mut flags = Vec::new();
    let mut specs = Vec::new();
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg.starts_with('-') {
            flags.push(arg.clone());
            if matches!(
                arg.as_str(),
                "--node-gyp" | "--script-shell" | "--omit" | "--include"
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
    let cfg = super::ci::config(&flags)?;
    let options = super::ci::options(&cfg, false);
    let report = super::ci::script_arborist(&cfg, "rebuild")?
        .rebuild_filtered(options, |node, bundled| {
            specs.is_empty()
                || !bundled
                    && specs.iter().any(|spec| {
                        if spec.kind == Kind::Directory {
                            return spec
                                .fetch_spec
                                .as_deref()
                                .is_some_and(|path| Path::new(path) == cwd.join(&node.location));
                        }
                        spec.name.as_deref() == Some(&node.name)
                            && (matches!(spec.raw_spec.as_str(), "" | "*")
                                || node.version.as_deref().is_some_and(|version| {
                                    modpkg_node_semver::satisfies(version, &spec.raw_spec)
                                }))
                    })
        })
        .map_err(|e| e.to_string())?;
    if json {
        println!(
            "{}",
            serde_json::json!({"scripts":report.scripts_run,"linked":report.linked,"unreviewed":report.unreviewed})
        )
    } else {
        for name in report.unreviewed {
            eprintln!("mod warn unreviewed install script: {name}")
        }
        println!("rebuilt dependencies successfully");
    }
    Ok(())
}
