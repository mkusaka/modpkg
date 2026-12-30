//! npm/cli workspaces/libnpmversion. The caller opts in to git changes.
mod git;
use git::Git;
use modpkg_node_semver::{Options as SemverOptions, SemVer, clean, inc_with};
use modpkg_package_json::PackageJson;
use modpkg_run_script::{RunOptions, run_script_pkg};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub struct Options {
    pub preid: String,
    pub script_shell: Option<PathBuf>,
    pub ignore_scripts: bool,
    pub silent: bool,
    pub allow_same_version: bool,
    pub git_tag_version: bool,
    pub commit_hooks: bool,
    pub force: bool,
    pub sign_git_tag: bool,
    pub sign_git_commit: bool,
    pub tag_version_prefix: String,
    pub message: String,
}

impl Default for Options {
    fn default() -> Self {
        let mut options = Self::npm_defaults();
        options.git_tag_version = false;
        options
    }
}

impl Options {
    /// Request the upstream library defaults, including Git commits and tags.
    /// CLI callers keep Git writes opt-in with Options::default().
    pub fn npm_defaults() -> Self {
        Self {
            preid: String::new(),
            script_shell: None,
            ignore_scripts: false,
            silent: false,
            allow_same_version: false,
            git_tag_version: true,
            commit_hooks: true,
            force: false,
            sign_git_tag: false,
            sign_git_commit: false,
            tag_version_prefix: "v".into(),
            message: "v%s".into(),
        }
    }
}

fn next_version(
    git: &Git<'_>,
    current: &str,
    requested: &str,
    opts: &Options,
) -> Result<String, String> {
    let loose = SemverOptions {
        loose: true,
        ..Default::default()
    };
    let previous = clean(current);
    let next = if let Ok(version) = SemVer::parse_with(requested, loose) {
        version.to_string()
    } else if requested == "from-git" {
        git::retrieve_tag(git)?
    } else {
        previous
            .as_deref()
            .and_then(|v| inc_with(v, requested, loose, &opts.preid, Some(false)))
            .ok_or_else(|| format!("Invalid version: {requested}"))?
    };
    if !opts.allow_same_version && previous.as_ref() == Some(&next) {
        return Err("Version not changed".into());
    }
    Ok(next)
}

pub fn version(root: &Path, requested: &str, opts: &Options) -> Result<String, String> {
    version_with_env(root, requested, opts, &BTreeMap::new())
}

/// Pass the CLI's lifecycle environment to release hooks without changing
/// process globals. Version-specific keys take precedence over the caller.
pub fn version_with_env(
    root: &Path,
    requested: &str,
    opts: &Options,
    env: &BTreeMap<String, String>,
) -> Result<String, String> {
    if root.join("package.json").is_symlink() {
        return Err("Refusing to update a symlinked manifest".into());
    }
    let mut pkg = PackageJson::load(root)?;
    version_with_package_env(&mut pkg, requested, opts, env)
}

/// Use an already loaded manifest, preserving its original path and formatting.
pub fn version_with_package(
    pkg: &mut PackageJson,
    requested: &str,
    opts: &Options,
) -> Result<String, String> {
    version_with_package_env(pkg, requested, opts, &BTreeMap::new())
}

fn version_with_package_env(
    pkg: &mut PackageJson,
    requested: &str,
    opts: &Options,
    env: &BTreeMap<String, String>,
) -> Result<String, String> {
    let root = pkg
        .filename
        .parent()
        .ok_or("Missing package directory")?
        .to_owned();
    if !pkg.filename.ends_with("package.json")
        || pkg.filename.is_symlink()
        || !pkg.content.is_object()
    {
        return Err("Expected an ordinary package manifest".into());
    }
    let git = |args: &[&str]| git::spawn(&root, args);
    update(&root, pkg, requested, opts, env, &git)
}

fn update(
    root: &Path,
    pkg: &mut PackageJson,
    requested: &str,
    opts: &Options,
    env: &BTreeMap<String, String>,
    git: &Git<'_>,
) -> Result<String, String> {
    let old = pkg.content["version"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("0.0.0")
        .to_owned();
    let new = next_version(git, &old, requested, opts)?;
    let do_git = git::preflight(root, git, &new, opts)?;
    let hook = |event: &str, pkg: &PackageJson| -> Result<(), String> {
        if opts.ignore_scripts {
            return Ok(());
        }
        let mut options = RunOptions::new(root, event);
        options.inherit = true;
        options.env.clone_from(env);
        if opts.silent {
            options
                .env
                .insert("npm_config_loglevel".into(), "silent".into());
        }
        options.script_shell.clone_from(&opts.script_shell);
        options.env.insert("npm_command".into(), "version".into());
        options.env.insert("npm_old_version".into(), old.clone());
        options.env.insert("npm_new_version".into(), new.clone());
        let out = run_script_pkg(&options, &pkg.content).map_err(|e| e.to_string())?;
        if out.code != 0 {
            return Err(format!("{event} failed with code {}", out.code));
        }
        Ok(())
    };
    hook("preversion", pkg)?;
    let path = root.join("package-lock.json");
    let mut lock = if path.try_exists().map_err(|e| e.to_string())? {
        if path.is_symlink() {
            return Err("Refusing to update a symlinked lockfile".into());
        }
        Some(PackageJson::load_file(&path)?)
    } else {
        None
    };
    pkg.content["version"] = new.clone().into();
    pkg.content.as_object_mut().unwrap().shift_remove("_id");
    pkg.save().map_err(|e| e.to_string())?;
    if let Some(lock) = lock.as_mut() {
        lock.content["version"] = new.clone().into();
        lock.content.as_object_mut().unwrap().shift_remove("_id");
        if lock.content["packages"][""].is_object() {
            lock.content["packages"][""]["version"] = new.clone().into();
        }
        lock.save().map_err(|e| e.to_string())?;
    }
    hook("version", pkg)?;
    if do_git {
        git::commit(git, &new, opts, lock.is_some())?;
    }
    hook("postversion", pkg)?;
    Ok(new)
}

#[cfg(test)]
mod tests;
