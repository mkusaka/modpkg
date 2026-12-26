//! Local execution paths from npm/cli workspaces/libnpmexec. See LICENSE.
use modpkg_bin_links::bins;
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use modpkg_run_script::{RunOptions, run_script_pkg};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn get_bin_from_manifest(pkg: &Value) -> Result<String, String> {
    let entries = bins(pkg);
    let name = pkg["name"].as_str().and_then(|s| s.rsplit('/').next());
    if let Some((key, path)) = entries.first()
        && entries.iter().all(|(_, p)| p == path)
    {
        return Ok(key.clone());
    }
    entries
        .into_iter()
        .find(|(key, _)| Some(key.as_str()) == name)
        .map(|(key, _)| key)
        .ok_or_else(|| "could not determine executable to run".into())
}

fn installed(root: &Path, raw: &str) -> Result<(PathBuf, Value), String> {
    let spec = npa(raw, root).map_err(|e| e.to_string())?;
    let name = spec
        .name
        .as_deref()
        .filter(|_| matches!(spec.kind, Kind::Version | Kind::Range))
        .ok_or_else(|| {
            format!("ENOTSUP: expected an installed package name or version range: {raw}")
        })?;
    for dir in root.ancestors() {
        let modules = dir.join("node_modules");
        let path = modules.join(name);
        if path.join("package.json").is_file() {
            let pkg = PackageJson::load(&path)?.content;
            if pkg["name"] == name
                && (spec.raw_spec == "*"
                    || pkg["version"]
                        .as_str()
                        .is_some_and(|v| modpkg_node_semver::satisfies(v, &spec.raw_spec)))
            {
                return Ok((modules, pkg));
            }
            break;
        }
    }
    Err(format!(
        "ENOENT: no locally installed package matching {raw}"
    ))
}

fn local_bin(modules: &Path, name: &str) -> Option<PathBuf> {
    if matches!(name, "" | "." | "..") || name.contains(['/', '\\', ':']) {
        return None;
    }
    let file = modules.join(".bin").join(name);
    #[cfg(windows)]
    for suffix in [".cmd", ".exe", ".bat"] {
        let shim = file.with_file_name(format!("{name}{suffix}"));
        if shim.is_file() {
            return Some(shim);
        }
    }
    file.is_file().then_some(file)
}

fn resolve_bin(root: &Path, cmd: &str, implicit: bool) -> Result<PathBuf, String> {
    if let Some(bin) = root
        .ancestors()
        .find_map(|dir| local_bin(&dir.join("node_modules"), cmd))
    {
        return Ok(bin);
    }
    if implicit {
        let (modules, pkg) = installed(root, cmd)?;
        let name = get_bin_from_manifest(&pkg)?;
        if let Some(bin) = local_bin(&modules, &name) {
            return Ok(bin);
        }
    }
    Err(format!("ENOENT: local executable not found for {cmd}"))
}

fn quoted(path: &Path) -> Result<String, String> {
    let path = path.to_str().ok_or("EINVALIDCOMMAND: invalid UTF-8 path")?;
    #[cfg(windows)]
    {
        if path.contains(['"', '%', '!']) || path.chars().any(char::is_control) {
            return Err("EINVALIDCOMMAND: invalid executable name for cmd.exe".into());
        }
        Ok(format!("\"{path}\""))
    }
    #[cfg(not(windows))]
    Ok(format!("'{}'", path.replace('\'', "'\\''")))
}

pub fn exec(
    root: &Path,
    cwd: &Path,
    packages: &[String],
    call: Option<&str>,
    args: &[String],
) -> Result<i32, String> {
    exec_with_options(root, RunOptions::new(cwd, "npx"), packages, call, args)
}

fn self_bin(root: &Path, pkg: &Value, command: &str) -> Result<Option<String>, String> {
    let Some((_, file)) = bins(pkg).into_iter().find(|(name, _)| name == command) else {
        return Ok(None);
    };
    let file = root.join(file).canonicalize().map_err(|e| e.to_string())?;
    if !file.starts_with(root.canonicalize().map_err(|e| e.to_string())?) || !file.is_file() {
        return Err("Invalid project executable path".into());
    }
    let path = quoted(&file)?;
    if matches!(
        file.extension().and_then(|s| s.to_str()),
        Some("js" | "cjs" | "mjs")
    ) {
        Ok(Some(format!("node {path}")))
    } else {
        Ok(Some(path))
    }
}

pub fn exec_with_options(
    root: &Path,
    mut opts: RunOptions,
    packages: &[String],
    call: Option<&str>,
    args: &[String],
) -> Result<i32, String> {
    let pkg = PackageJson::load(root)
        .map(|mut p| {
            let _ = p.normalize();
            p.content
        })
        .unwrap_or_default();
    opts.env
        .entry("npm_command".into())
        .or_insert_with(|| "exec".into());
    opts.inherit = true;
    for package in packages {
        installed(root, package)?;
    }
    opts.cmd = Some(match (call, args) {
        (Some(command), []) if !command.is_empty() => command.to_owned(),
        (None, [command, tail @ ..]) => {
            opts.args = tail.to_vec();
            if packages.is_empty()
                && let Some(local) = self_bin(root, &pkg, command)?
            {
                local
            } else {
                quoted(&resolve_bin(root, command, packages.is_empty())?)?
            }
        }
        _ => {
            return Err(
                "EUSAGE: exec requires either --call <script> or -- <command> [args...]".into(),
            );
        }
    });
    run_script_pkg(&opts, &pkg)
        .map(|result| result.code)
        .map_err(|e| e.to_string())
}

/// Resolve locally first. Once a local command is launched, never retry it
/// against a remote package in response to a nonzero exit or shell error.
pub fn needs_install(root: &Path, packages: &[String], args: &[String]) -> bool {
    if !packages.is_empty() {
        return packages.iter().any(|p| installed(root, p).is_err());
    }
    let Some(cmd) = args.first() else {
        return false;
    };
    let project = PackageJson::load(root)
        .is_ok_and(|pkg| bins(&pkg.content).iter().any(|(name, _)| name == cmd));
    !project && resolve_bin(root, cmd, true).is_err()
}

/// Only a bin declared by a requested package can supply the implicit command.
pub fn exec_installed(
    root: &Path,
    mut opts: RunOptions,
    prefix: &Path,
    names: &[String],
    implicit: bool,
    call: Option<&str>,
    args: &[String],
) -> Result<i32, String> {
    let modules = prefix.join("node_modules");
    opts.bin_paths.insert(0, modules.join(".bin"));
    opts.cmd = Some(match (call, args) {
        (Some(cmd), []) if !cmd.is_empty() => cmd.into(),
        (None, [command, tail @ ..]) => {
            let mut target = None;
            for name in names {
                let dir = modules.join(name);
                let pkg = PackageJson::load(&dir)?.content;
                if pkg["name"] != *name {
                    return Err("EMANIFESTMISMATCH: unexpected installed package".into());
                }
                let bin = if implicit {
                    get_bin_from_manifest(&pkg)?
                } else {
                    command.clone()
                };
                if bins(&pkg).iter().any(|(k, _)| k == &bin) {
                    let shim = local_bin(&modules, &bin).ok_or("Missing installed executable")?;
                    #[cfg(unix)]
                    if !shim
                        .canonicalize()
                        .map_err(|e| e.to_string())?
                        .starts_with(dir.canonicalize().map_err(|e| e.to_string())?)
                    {
                        return Err("EINVALIDCOMMAND: unexpected executable target".into());
                    }
                    target = Some(quoted(&shim)?);
                    break;
                }
            }
            opts.args = tail.to_vec();
            target.ok_or("No requested package provides this executable")?
        }
        _ => return Err("EUSAGE: expected command or --call".into()),
    });
    opts.inherit = true;
    let pkg = PackageJson::load(root)
        .map(|p| p.content)
        .unwrap_or_default();
    run_script_pkg(&opts, &pkg)
        .map(|s| s.code)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // workspaces/libnpmexec/test/get-bin-from-manifest.js
    #[test]
    fn extract_scope_and_choose_alias() {
        assert_eq!(
            get_bin_from_manifest(&json!({"name":"@npmcli/foo","bin":{"foo":"foo","bar":"bar"}}))
                .unwrap(),
            "foo"
        );
        assert_eq!(
            get_bin_from_manifest(&json!({"name":"pkg","bin":{"foo":"same","bar":"same"}}))
                .unwrap(),
            "foo"
        );
    }
    #[test]
    fn no_bin_or_ambiguous_bin() {
        for pkg in [
            json!({"name":"lorem","bin":{"foo":"foo","bar":"bar"}}),
            json!({"name":"foo"}),
        ] {
            assert_eq!(
                get_bin_from_manifest(&pkg).unwrap_err(),
                "could not determine executable to run"
            );
        }
    }
}
