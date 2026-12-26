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
