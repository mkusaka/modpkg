//! Local execution paths from npm/cli workspaces/libnpmexec. See LICENSE.
pub mod cache;
mod directory_cache;
mod global;
mod local;
pub use global::exec_global;
mod run_script;
pub use run_script::{interactive, interactive_in_workspace};
pub mod strict_allow_scripts_preflight;
mod with_lock;
pub use local::installed_tag;
use modpkg_bin_links::bins;
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use modpkg_run_script::{RunOptions, run_script_pkg};
use serde_json::Value;
use std::path::{Path, PathBuf};
pub use with_lock::{release_locks_on_exit, with_lock};

/// Resolve the implicit command before installing a registry package and
/// check it again against the installed manifest before running its shim.
pub fn get_bin_from_manifest(pkg: &Value) -> Result<String, String> {
    let entries = bins(pkg);
    if let Some((key, path)) = entries.first()
        && entries.iter().all(|(_, p)| p == path)
    {
        return Ok(key.clone());
    }
    // get-bin-from-manifest.js only strips an initial @scope/. Taking
    // the final path component can select the wrong executable when the
    // name is malformed. Aliases above do not depend on a name at all.
    let missing = |kind: &str| format!("Cannot read properties of {kind} (reading 'replace')");
    let name = match pkg.get("name") {
        Some(Value::String(name)) => name.as_str(),
        Some(Value::Null) => return Err(missing("null")),
        None => return Err(missing("undefined")),
        Some(_) => return Err("mani.name.replace is not a function".into()),
    };
    let name = name
        .strip_prefix('@')
        .and_then(|rest| rest.split_once('/'))
        .filter(|(scope, _)| !scope.is_empty())
        .map_or(name, |(_, package)| package);
    entries
        .into_iter()
        .find(|(key, _)| key == name)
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
            let pkg = local::manifest(&path)?;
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

fn resolve_bin(root: &Path, cmd: &str, implicit: bool) -> Result<(PathBuf, String), String> {
    if let Some(bin) = local::local_file_exists(root, cmd, root.ancestors().last().unwrap_or(root))
    {
        return Ok((bin, cmd.to_owned()));
    }
    if implicit {
        let (modules, pkg) = installed(root, cmd)?;
        let name = get_bin_from_manifest(&pkg)?;
        if let Some(bin) = local_bin(&modules, &name) {
            return Ok((bin, name));
        }
    }
    Err(format!("ENOENT: local executable not found for {cmd}"))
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

fn self_bin(root: &Path, pkg: &Value, command: &str) -> Result<Option<PathBuf>, String> {
    let Some((_, file)) = bins(pkg).into_iter().find(|(name, _)| name == command) else {
        return Ok(None);
    };
    let file = root.join(file).canonicalize().map_err(|e| e.to_string())?;
    if !file.starts_with(root.canonicalize().map_err(|e| e.to_string())?) || !file.is_file() {
        return Err("Invalid project executable path".into());
    }
    Ok(Some(file))
}

pub fn exec_with_options(
    root: &Path,
    opts: RunOptions,
    packages: &[String],
    call: Option<&str>,
    args: &[String],
) -> Result<i32, String> {
    exec_with_directory_cache(root, opts, packages, call, args, None)
}

/// Persist explicit directory commands when the caller provides an _npx
/// directory. Project bins and registry packages have separate lookup rules.
pub fn exec_with_directory_cache(
    root: &Path,
    opts: RunOptions,
    packages: &[String],
    call: Option<&str>,
    args: &[String],
    cache: Option<&Path>,
) -> Result<i32, String> {
    exec_local_with_notice(root, opts, packages, call, args, cache, None)
}

/// Metadata and diagnostics for the final script launch. Bin lookup
/// still uses the workspace package. The optional shell renderer should
/// only be enabled for trusted, explicitly selected executable paths.
#[derive(Default)]
pub struct ExecContext<'a> {
    pub interactive: Option<Interactive<'a>>,
    pub project: Option<&'a Value>,
    pub notice: Option<&'a mut dyn FnMut(&str)>,
    pub missing_shell: Option<fn(&Path, &Path) -> String>,
}

/// Callers opt in to a shell without a command. Resolve requested packages
/// first so their verified bin paths are available for the shell's lifetime.
pub struct Interactive<'a> {
    pub workspace: Option<&'a str>,
    pub tty: bool,
    pub ci: bool,
    pub color: bool,
    pub output: &'a mut dyn FnMut(&str),
}

impl Interactive<'_> {
    fn run(
        self,
        opts: RunOptions,
        project: &Value,
        notice: Option<&mut dyn FnMut(&str)>,
        missing_shell: Option<fn(&Path, &Path) -> String>,
    ) -> Result<i32, String> {
        interactive_in_workspace(
            opts,
            self.workspace,
            self.tty,
            self.ci,
            self.color,
            self.output,
            |shell| {
                if let Some(notice) = notice {
                    notice(
                        shell
                            .script_shell
                            .as_deref()
                            .and_then(|p| p.to_str())
                            .unwrap_or("sh"),
                    );
                }
                launch(shell, project, missing_shell)
            },
        )
    }
}

/// Start an already prepared npx script and preserve explicit shell diagnostics.
pub fn launch(
    opts: &RunOptions,
    pkg: &Value,
    missing_shell: Option<fn(&Path, &Path) -> String>,
) -> Result<i32, String> {
    run_script_pkg(opts, pkg)
        .map(|result| result.code)
        .map_err(|error| {
            if let (std::io::ErrorKind::NotFound, Some(render), Some(shell)) =
                (error.kind(), missing_shell, opts.script_shell.as_deref())
            {
                return render(shell, &opts.path);
            }
            error.to_string()
        })
}

/// Report the logical executable only after package and bin resolution.
/// Local shims and absolute filesystem paths stay out of the notice.
pub fn exec_local_with_notice(
    root: &Path,
    opts: RunOptions,
    packages: &[String],
    call: Option<&str>,
    args: &[String],
    cache: Option<&Path>,
    notice: Option<&mut dyn FnMut(&str)>,
) -> Result<i32, String> {
    exec_local_with_context(
        root,
        opts,
        packages,
        call,
        args,
        cache,
        ExecContext {
            notice,
            ..Default::default()
        },
    )
}

pub fn exec_local_with_context(
    root: &Path,
    opts: RunOptions,
    packages: &[String],
    call: Option<&str>,
    args: &[String],
    cache: Option<&Path>,
    context: ExecContext<'_>,
) -> Result<i32, String> {
    exec_local_with_options(
        root,
        opts,
        packages,
        (call, args),
        cache.map(|path| (path, cache::CommandOptions::default())),
        context,
        |_| Ok(true),
    )
}

/// Validate caller-selected directory manifests before exposing commands.
/// The persistent cache remains metadata only and never supplies a command.
pub fn exec_local_with_options(
    root: &Path,
    mut opts: RunOptions,
    packages: &[String],
    (call, args): (Option<&str>, &[String]),
    cache: Option<(&Path, cache::CommandOptions)>,
    context: ExecContext<'_>,
    include: impl Fn(&Value) -> Result<bool, String>,
) -> Result<i32, String> {
    let ExecContext {
        interactive,
        project,
        notice,
        missing_shell,
    } = context;
    let pkg = project_manifest(root);
    run_script::defaults(&mut opts);
    let no_bins = cache.is_some_and(|(_, options)| options.no_bin_links);
    let mut directories = vec![];
    let mut shims = None;
    for package in packages {
        if let Some(dir) = local::path(root, package) {
            let mut local = local::Directory::open(dir)?;
            local.omitted = !include(&local.pkg)?;
            if !local.omitted && !no_bins && (call.is_some() || interactive.is_some()) {
                if shims.is_none() {
                    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
                    opts.bin_paths.insert(0, tmp.path().to_owned());
                    shims = Some(tmp);
                }
                if let Some(tmp) = &shims {
                    local.expose(tmp.path())?;
                }
            }
            directories.push(local);
        } else {
            installed(root, package)?;
        }
    }
    // As in npm, a directory request is keyed by its resolved source, not
    // by the command or --call text. Never treat an installed registry
    // dependency as a live link when handling a mixed request.
    if let Some((dir, options)) = cache
        && !directories.is_empty()
        && directories.len() == packages.len()
    {
        let wrappers = shims.as_ref().map(|tmp| tmp.path());
        directory_cache::prepare(dir, &directories, wrappers, options)
            .map_err(|e| e.to_string())?;
    }
    if call.is_none()
        && args.is_empty()
        && let Some(session) = interactive
    {
        return session.run(opts, project.unwrap_or(&pkg), notice, missing_shell);
    }
    opts.cmd = Some(match (call, args) {
        (Some(command), _) if !command.is_empty() => {
            run_script::call_script(command, args, &mut opts)
        }
        (None, [command, tail @ ..]) => {
            opts.args = tail.to_vec();
            let mut name = command.to_owned();
            // libnpmexec exposes both project and explicit source bins through
            // directory installs. With bin links disabled, only an existing
            // shim on the local search path may supply the requested command.
            let source_command = |bin: &str, source: &Path, opts: &mut RunOptions| {
                if no_bins {
                    // The owner may declare the bin while npm runs it from a
                    // workspace. set-path.js starts at the child directory.
                    let (shim, _) = resolve_bin(&opts.path, bin, false)
                        .map_err(|_| "Missing installed executable".to_owned())?;
                    run_script::command(&shim, false, opts)
                } else {
                    run_script::command(source, true, opts)
                }
            };
            let script = if packages.is_empty()
                && let Some(local) = self_bin(root, &pkg, command)?
            {
                source_command(command, &local, &mut opts)?
            } else if packages.is_empty()
                && let Some(dir) = local::path(root, command)
            {
                let mut local = local::Directory::open(dir)?;
                let bin = get_bin_from_manifest(&local.pkg)?;
                let path = local
                    .command(&bin)?
                    .ok_or("could not determine executable to run")?;
                local.omitted = !include(&local.pkg)?;
                if let Some((dir, options)) = cache {
                    let sources = std::slice::from_ref(&local);
                    directory_cache::prepare(dir, sources, None, options)
                        .map_err(|e| e.to_string())?;
                    if local.command(&bin)?.as_ref() != Some(&path) {
                        return Err("ECOMPROMISED".into());
                    }
                }
                if local.omitted {
                    return Err("Missing installed executable".into());
                }
                name = bin;
                source_command(&name, &path, &mut opts)?
            } else if let Some(cmd) = directories
                .iter()
                .filter(|local| !local.omitted)
                .find_map(|local| local.command(command).transpose())
            {
                source_command(command, &cmd?, &mut opts)?
            } else {
                let (path, bin) = resolve_bin(root, command, packages.is_empty())?;
                name = bin;
                run_script::command(&path, false, &mut opts)?
            };
            if let Some(notice) = notice {
                notice(&run_script::notice_line(&opts, &name, tail)?);
            }
            script
        }
        _ => {
            return Err(
                "EUSAGE: exec requires either --call <script> or -- <command> [args...]".into(),
            );
        }
    });
    launch(&opts, project.unwrap_or(&pkg), missing_shell)
}

/// Resolve locally first. Once a local command is launched, never retry it
/// against a remote package in response to a nonzero exit or shell error.
pub fn needs_install(root: &Path, packages: &[String], args: &[String]) -> bool {
    if !packages.is_empty() {
        return packages
            .iter()
            .any(|p| local::path(root, p).is_none() && installed(root, p).is_err());
    }
    let Some(cmd) = args.first() else {
        return false;
    };
    if local::path(root, cmd).is_some() {
        return false;
    }
    let project =
        local::manifest(root).is_ok_and(|pkg| bins(&pkg).iter().any(|(name, _)| name == cmd));
    !project && resolve_bin(root, cmd, true).is_err()
}

/// Only a bin declared by a requested package can supply the implicit command.
pub fn exec_installed(
    root: &Path,
    opts: RunOptions,
    prefix: &Path,
    names: &[String],
    implicit: bool,
    call: Option<&str>,
    args: &[String],
) -> Result<i32, String> {
    exec_installed_with_notice(root, opts, prefix, names, implicit, (call, args), None)
}

/// Announce the selected package bin after validating the installed shim.
/// The CLI controls log filtering and redaction for the entire invocation.
pub fn exec_installed_with_notice(
    root: &Path,
    opts: RunOptions,
    prefix: &Path,
    names: &[String],
    implicit: bool,
    (call, args): (Option<&str>, &[String]),
    notice: Option<&mut dyn FnMut(&str)>,
) -> Result<i32, String> {
    exec_installed_with_context(
        root,
        opts,
        prefix,
        names,
        implicit,
        (call, args),
        ExecContext {
            notice,
            ..Default::default()
        },
    )
}

pub fn exec_installed_with_context(
    root: &Path,
    mut opts: RunOptions,
    prefix: &Path,
    names: &[String],
    implicit: bool,
    (call, args): (Option<&str>, &[String]),
    context: ExecContext<'_>,
) -> Result<i32, String> {
    let ExecContext {
        interactive,
        project,
        notice,
        missing_shell,
    } = context;
    run_script::defaults(&mut opts);
    let modules = prefix.join("node_modules");
    opts.bin_paths.insert(0, modules.join(".bin"));
    if call.is_none()
        && args.is_empty()
        && let Some(session) = interactive
    {
        return session.run(
            opts,
            &context_manifest(root, project),
            notice,
            missing_shell,
        );
    }
    opts.cmd = Some(match (call, args) {
        (Some(cmd), _) if !cmd.is_empty() => run_script::call_script(cmd, args, &mut opts),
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
                    #[cfg(windows)]
                    if opts
                        .script_shell
                        .as_deref()
                        .and_then(Path::file_stem)
                        .and_then(|name| name.to_str())
                        .is_some_and(|shell| shell.eq_ignore_ascii_case("cmd"))
                        && let Some((_, file)) = bins(&pkg).into_iter().find(|(key, _)| key == &bin)
                        && matches!(
                            Path::new(&file).extension().and_then(|s| s.to_str()),
                            Some("js" | "cjs" | "mjs")
                        )
                    {
                        let script = dir.join(file).canonicalize().map_err(|e| e.to_string())?;
                        let base = dir.canonicalize().map_err(|e| e.to_string())?;
                        if !script.starts_with(&base) || !script.is_file() {
                            return Err("EINVALIDCOMMAND: unexpected executable target".into());
                        }
                        let project = context_manifest(root, project);
                        if let Some(notice) = notice {
                            notice(&run_script::notice_line(&opts, &bin, tail)?);
                        }
                        opts.args = tail.to_vec();
                        return modpkg_run_script::node_bin(&opts, &project, &script)
                            .map_err(|e| e.to_string());
                    }
                    target = Some((shim, bin));
                    break;
                }
            }
            let (shim, bin) = target.ok_or("No requested package provides this executable")?;
            opts.args = tail.to_vec();
            let script = run_script::command(&shim, false, &mut opts)?;
            if let Some(notice) = notice {
                notice(&run_script::notice_line(&opts, &bin, tail)?);
            }
            script
        }
        _ => return Err("EUSAGE: expected command or --call".into()),
    });
    launch(&opts, &context_manifest(root, project), missing_shell)
}

/// libnpmexec normalizes the project's lifecycle metadata independently
/// of the selected executable. A missing or malformed manifest is optional.
pub fn project_manifest(root: &Path) -> Value {
    local::manifest(root).unwrap_or_else(|_| serde_json::json!({}))
}

fn context_manifest<'a>(root: &Path, project: Option<&'a Value>) -> std::borrow::Cow<'a, Value> {
    match project {
        Some(pkg) => std::borrow::Cow::Borrowed(pkg),
        None => std::borrow::Cow::Owned(project_manifest(root)),
    }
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
    // npm/cli 7acc3775 workspaces/libnpmexec/test/get-bin-from-manifest.js
    // "extract scope from manifest name with multiple bins".
    #[test]
    fn only_a_single_nonempty_scope_prefix_is_removed() {
        let mut pkg = json!({"bin":{"pkg":"one.js","other":"two.js"}});
        assert_eq!(
            get_bin_from_manifest(&pkg).unwrap_err(),
            "Cannot read properties of undefined (reading 'replace')"
        );
        pkg["name"] = Value::Null;
        assert_eq!(
            get_bin_from_manifest(&pkg).unwrap_err(),
            "Cannot read properties of null (reading 'replace')"
        );
        for name in ["owner/pkg", "@/pkg", "@owner/nested/pkg"] {
            pkg["name"] = name.into();
            assert_eq!(
                get_bin_from_manifest(&pkg).unwrap_err(),
                "could not determine executable to run"
            );
        }
        pkg["name"] = json!(42);
        assert_eq!(
            get_bin_from_manifest(&pkg).unwrap_err(),
            "mani.name.replace is not a function"
        );
        pkg["bin"]["other"] = "one.js".into();
        assert_eq!(get_bin_from_manifest(&pkg).unwrap(), "pkg");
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
