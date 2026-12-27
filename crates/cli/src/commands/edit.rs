//! npm edit resolves nested and scoped packages before invoking the editor.
use crate::utils::resolve_allow_scripts::{Mode, policy};
use modpkg_config::{Config, Source};
use std::{collections::BTreeMap, env, process::Command};
pub fn edit(args: &[String]) -> Result<(), String> {
    let mut cli = BTreeMap::new();
    let mut spec = None;
    let mut it = args.iter();
    let usage = "EUSAGE: mod edit <package> [--editor command]";
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--editor" | "--script-shell" => {
                cli.insert(arg[2..].to_owned(), it.next().ok_or(usage)?.clone());
            }
            s if s.starts_with("--editor=") || s.starts_with("--script-shell=") => {
                let (k, v) = s[2..].split_once('=').unwrap();
                cli.insert(k.to_owned(), v.to_owned());
            }
            "--ignore-scripts" | "--foreground-scripts" | "--dangerously-allow-all-scripts" => {
                cli.insert(arg[2..].to_owned(), "true".into());
            }
            "--no-ignore-scripts" => {
                cli.insert("ignore-scripts".into(), "false".into());
            }
            s if !s.starts_with('-') && spec.is_none() => spec = Some(s),
            _ => return Err(usage.into()),
        }
    }
    let prefix = super::prefix::local_prefix()?;
    let root = prefix.canonicalize().map_err(|e| e.to_string())?;
    let mut parts = spec.ok_or(usage)?.split('/');
    let mut dir = root.clone();
    while let Some(part) = parts.next() {
        let name = if part.starts_with('@') {
            format!("{part}/{}", parts.next().ok_or(usage)?)
        } else {
            part.to_string()
        };
        if name.is_empty()
            || name == "node_modules"
            || name.contains(['\\', ':'])
            || name.starts_with('.')
        {
            return Err(usage.into());
        }
        modpkg_npm_package_arg::resolve(Some(&name), "*", &root).map_err(|_| usage)?;
        dir = dir.join("node_modules").join(name);
    }
    let validate = || {
        if !dir
            .symlink_metadata()
            .map_err(|e| format!("lstat: {e}"))?
            .is_dir()
            || dir.canonicalize().map_err(|e| e.to_string())? != dir
            || dir.join("package.json").is_symlink()
        {
            return Err("EINVALIDLOCATION: expected an installed directory".to_string());
        }
        Ok(())
    };
    validate()?;
    let cfg = Config::load_with_cli(&root, &cli).map_err(|e| e.to_string())?;
    // Project configuration must not choose an executable on the user's behalf.
    let editor = cfg
        .get("editor")
        .filter(|_| {
            matches!(
                cfg.source("editor"),
                Some(Source::Cli | Source::Environment | Source::User)
            )
        })
        .map(str::to_owned)
        .or_else(|| env::var("VISUAL").ok())
        .or_else(|| env::var("EDITOR").ok())
        .unwrap_or_else(|| {
            if cfg!(windows) {
                "notepad".into()
            } else {
                "vi".into()
            }
        });
    let mut argv = editor.split_whitespace();
    let status = Command::new(argv.next().ok_or(usage)?)
        .args(argv)
        // Keep the caller's path spelling for external editors. Canonical
        // paths on Windows otherwise introduce a verbatim namespace.
        .arg(prefix.join(dir.strip_prefix(&root).map_err(|_| usage)?))
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!(
            "editor process exited with code: {}",
            status.code().unwrap_or(1)
        ));
    }
    validate()?;
    if !dir.join("package.json").exists() {
        println!("rebuilt dependencies successfully");
        return Ok(());
    }
    let opts = super::ci::options(&cfg, false);
    let env = super::script_env::script_env(&cfg, &root, "edit");
    let scripts = policy(&cfg, &root, Mode::Project)?;
    let shell = cfg
        .get("script-shell")
        .filter(|v| !v.is_empty())
        .map(Into::into);
    let key = dir
        .strip_prefix(&root)
        .map_err(|_| usage)?
        .to_str()
        .ok_or(usage)?
        .replace('\\', "/");
    let report = modpkg_arborist::Arborist::new(root)
        .with_script_policy(scripts)
        .with_allow_all_scripts(cli.contains_key("dangerously-allow-all-scripts"))
        .with_script_options(env, shell, cfg.get("foreground-scripts") == Some("true"))
        .rebuild_filtered(opts, |node, bundled| !bundled && node.location == key)
        .map_err(|e| format!("command failed: {e}"))?;
    for name in report.unreviewed {
        eprintln!("mod warn unreviewed install script: {name}");
    }
    println!("rebuilt dependencies successfully");
    Ok(())
}
