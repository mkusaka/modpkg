//! npm/cli workspaces/libnpmversion. The caller opts in to git changes.
use modpkg_node_semver::{Options as SemverOptions, SemVer, clean, coerce_with, inc_with};
use modpkg_package_json::PackageJson;
use modpkg_run_script::{RunOptions, run_script_pkg};
use std::{path::Path, process::Command};

pub struct Options {
    pub preid: String,
    pub ignore_scripts: bool,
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
        Self {
            preid: String::new(),
            ignore_scripts: false,
            allow_same_version: false,
            git_tag_version: false,
            commit_hooks: true,
            force: false,
            sign_git_tag: false,
            sign_git_commit: false,
            tag_version_prefix: "v".into(),
            message: "v%s".into(),
        }
    }
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args[0],
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn next_version(
    root: &Path,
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
        let tag = git(root, &["describe", "--tags", "--abbrev=0", "--match=*.*.*"])?;
        coerce_with(
            &tag,
            SemverOptions {
                include_prerelease: true,
                ..loose
            },
            false,
        )
        .ok_or_else(|| format!("Tag is not a valid version: {tag}"))?
        .to_string()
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

fn commit(root: &Path, new: &str, opts: &Options, lock: bool) -> Result<(), String> {
    let message = opts.message.replace("%s", new);
    let mut files = vec!["package.json"];
    if lock && git(root, &["add", "--", "package-lock.json"]).is_ok() {
        files.push("package-lock.json");
    }
    git(root, &["add", "--", "package.json"])?;
    let mut args = vec!["commit", "-m", &message];
    if opts.sign_git_commit {
        args.push("-S");
    }
    if !opts.commit_hooks {
        args.push("--no-verify");
    }
    if opts.allow_same_version {
        args.push("--allow-empty");
    }
    args.push("--");
    args.extend(files);
    git(root, &args)?;
    let tag = format!("{}{new}", opts.tag_version_prefix);
    let mut args = vec!["tag"];
    if opts.sign_git_tag {
        args.push("-s");
    }
    if opts.allow_same_version {
        args.push("-f");
    }
    args.extend(["-m", &message, "--", &tag]);
    git(root, &args)?;
    Ok(())
}

pub fn version(root: &Path, requested: &str, opts: &Options) -> Result<String, String> {
    if root.join("package.json").is_symlink() {
        return Err("Refusing to update a symlinked manifest".into());
    }
    let mut pkg = PackageJson::load(root)?;
    let old = pkg.content["version"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("0.0.0")
        .to_owned();
    let new = next_version(root, &old, requested, opts)?;
    let do_git = opts.git_tag_version
        && git(root, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|s| s == "true");
    if do_git {
        if !git(root, &["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
            if !opts.force {
                return Err("Git working directory not clean.".into());
            }
            eprintln!("mod warn version Git working directory not clean, proceeding forcefully.");
        }
        let tag = format!("{}{new}", opts.tag_version_prefix);
        let reference = format!("refs/tags/{tag}");
        git(root, &["check-ref-format", &reference])?;
        if !opts.allow_same_version
            && git(root, &["show-ref", "--verify", "--quiet", &reference]).is_ok()
        {
            return Err(format!("Tag already exists: {tag}"));
        }
    }
    let hook = |event: &str, pkg: &PackageJson| -> Result<(), String> {
        if opts.ignore_scripts {
            return Ok(());
        }
        let mut options = RunOptions::new(root, event);
        options.inherit = true;
        options.env.insert("npm_command".into(), "version".into());
        options.env.insert("npm_old_version".into(), old.clone());
        options.env.insert("npm_new_version".into(), new.clone());
        let out = run_script_pkg(&options, &pkg.content).map_err(|e| e.to_string())?;
        if out.code != 0 {
            return Err(format!("{event} failed with code {}", out.code));
        }
        Ok(())
    };
    hook("preversion", &pkg)?;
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
        if lock.content["packages"][""].is_object() {
            lock.content["packages"][""]["version"] = new.clone().into();
        }
        lock.save().map_err(|e| e.to_string())?;
    }
    hook("version", &pkg)?;
    if do_git {
        commit(root, &new, opts, lock.is_some())?;
    }
    hook("postversion", &pkg)?;
    Ok(new)
}
