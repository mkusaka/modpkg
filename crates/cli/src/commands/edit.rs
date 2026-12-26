//! npm edit resolves nested and scoped packages before invoking the editor.
use std::{env, process::Command};
pub fn edit(args: &[String]) -> Result<(), String> {
    let mut editor = None;
    let mut spec = None;
    let mut it = args.iter();
    let usage = "EUSAGE: mod edit <package> [--editor command]";
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--editor" => editor = Some(it.next().ok_or(usage)?.clone()),
            s if s.starts_with("--editor=") => editor = Some(s[9..].to_owned()),
            s if !s.starts_with('-') && spec.is_none() => spec = Some(s),
            _ => return Err(usage.into()),
        }
    }
    let root = super::prefix::local_prefix()?
        .canonicalize()
        .map_err(|e| e.to_string())?;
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
    if dir.canonicalize().map_err(|e| e.to_string())? != dir
        || !dir.join("package.json").is_file()
        || dir.join("package.json").is_symlink()
    {
        return Err("EINVALIDLOCATION: expected an installed directory".into());
    }
    let editor = editor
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
        .arg(&dir)
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("editor process exited with {status}"));
    }
    let opts = super::ci::options(
        &modpkg_config::Config::load(&root).map_err(|e| e.to_string())?,
        false,
    );
    let key = dir
        .strip_prefix(&root)
        .map_err(|_| usage)?
        .to_str()
        .ok_or(usage)?
        .replace('\\', "/");
    modpkg_arborist::Arborist::new(root)
        .rebuild(opts, &[key])
        .map_err(|e| e.to_string())?;
    Ok(())
}
