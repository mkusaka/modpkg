//! commit.js, tag.js, enforce-clean.js and retrieve-tag.js.
use super::Options;
use modpkg_node_semver::{Options as SemverOptions, coerce_with};
use std::{io::ErrorKind, path::Path, process::Command};

pub(super) type Git<'a> = dyn Fn(&[&str]) -> Result<String, String> + 'a;

pub(super) fn spawn(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|e| {
            if e.kind() == ErrorKind::NotFound {
                "ENOGIT".to_owned()
            } else {
                e.to_string()
            }
        })?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args[0],
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub(super) fn retrieve_tag(git: &Git<'_>) -> Result<String, String> {
    let tag = git(&["describe", "--tags", "--abbrev=0", "--match=*.*.*"])?;
    let tag = tag.trim();
    let opts = SemverOptions {
        loose: true,
        include_prerelease: true,
    };
    coerce_with(tag, opts, false)
        .map(|v| v.to_string())
        .ok_or_else(|| {
            format!(
                "Tag is not a valid version: {}",
                serde_json::Value::from(tag)
            )
        })
}

pub(super) fn enforce_clean(
    git: &Git<'_>,
    force: bool,
    mut warn: impl FnMut(&str),
) -> Result<bool, String> {
    match git(&["status", "--porcelain", "--untracked-files=no"]) {
        Err(e) if e == "ENOGIT" => {
            warn(
                "This is a Git checkout, but the git command was not found. npm could not create a Git tag for this release!",
            );
            Ok(false)
        }
        Err(e) => Err(e),
        Ok(s) if s.trim().is_empty() => Ok(true),
        Ok(_) if force => {
            warn("Git working directory not clean, proceeding forcefully.");
            Ok(true)
        }
        Ok(_) => Err("Git working directory not clean.".into()),
    }
}

pub(super) fn preflight(
    root: &Path,
    git: &Git<'_>,
    new: &str,
    opts: &Options,
) -> Result<bool, String> {
    if !opts.git_tag_version {
        return Ok(false);
    }
    let warn = |s: &str| eprintln!("mod warn version {s}");
    match git(&["rev-parse", "--is-inside-work-tree"]) {
        Ok(s) if s == "true" => {}
        Err(e) if e == "ENOGIT" && root.join(".git").exists() => {
            return enforce_clean(git, opts.force, warn);
        }
        _ => return Ok(false),
    }
    if !enforce_clean(git, opts.force, warn)? {
        return Ok(false);
    }
    let tag = format!("{}{new}", opts.tag_version_prefix);
    let reference = format!("refs/tags/{tag}");
    git(&["check-ref-format", &reference])?;
    if !opts.allow_same_version && git(&["show-ref", "--verify", "--quiet", &reference]).is_ok() {
        return Err(format!("Tag already exists: {tag}"));
    }
    Ok(true)
}

fn commit_args<'a>(message: &'a str, opts: &Options) -> Vec<&'a str> {
    let mut args = vec!["commit"];
    if !opts.commit_hooks {
        args.push("-n")
    }
    if opts.allow_same_version {
        args.push("--allow-empty")
    }
    if opts.sign_git_commit {
        args.push("-S")
    }
    args.extend(["-m", message]);
    args
}

fn tag_flags(opts: &Options) -> &'static str {
    match (opts.sign_git_tag, opts.allow_same_version) {
        (false, false) => "-m",
        (false, true) => "-fm",
        (true, false) => "-sm",
        (true, true) => "-sfm",
    }
}

pub(super) fn commit(git: &Git<'_>, new: &str, opts: &Options, lock: bool) -> Result<(), String> {
    let message = opts.message.replace("%s", new);
    git(&["add", "--", "package.json"])?;
    // Restrict the commit to the version files even with --force. Do not
    // include unrelated staged changes, or an ignored lockfile.
    let mut args = commit_args(&message, opts);
    args.extend(["--", "package.json"]);
    if lock && git(&["add", "--", "package-lock.json"]).is_ok() {
        args.push("package-lock.json");
    }
    git(&args)?;
    let tag = format!("{}{new}", opts.tag_version_prefix);
    git(&["tag", tag_flags(opts), &message, "--", &tag])?;
    Ok(())
}
