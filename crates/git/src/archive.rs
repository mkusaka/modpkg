//! Fetch a pinned object without creating a working tree or executing checkout hooks.
use crate::{
    revs::{git, remote_url},
    valid_sha,
};
use std::io::{Error, ErrorKind, Read, Result};
use std::process::Stdio;

mod local;
pub use local::{LocalCloneOptions, clone_local};

pub fn archive(remote: &str, sha: &str, offline: bool) -> Result<Vec<u8>> {
    archive_tree(remote, sha, offline, None)
}

/// Restrict the archive to a tree inside a verified commit. The directory is
/// a literal repo-relative path, never a Git pathspec or external filename.
pub fn archive_tree(
    remote: &str,
    sha: &str,
    offline: bool,
    subdir: Option<&str>,
) -> Result<Vec<u8>> {
    let tree = match subdir {
        None => format!("{sha}^{{tree}}"),
        Some(path) => {
            if path.contains([':', '\\'])
                || path.chars().any(char::is_control)
                || path.split('/').any(|part| {
                    matches!(part, "" | "." | "..")
                        || part.eq_ignore_ascii_case(".git")
                        || part.eq_ignore_ascii_case("node_modules")
                })
            {
                return Err(Error::new(
                    ErrorKind::InvalidInput,
                    "EINVALIDGIT: invalid git subdirectory",
                ));
            }
            format!("{sha}:{path}")
        }
    };
    let url = remote_url(remote, offline)?;
    let dir = tempfile::tempdir()?;
    fetch(dir.path(), &url, sha, true, 1)?;
    // A tree object avoids the commit-specific global PAX header.
    let mut child = git(dir.path(), &url)?
        .args(["archive", "--format=tar", "--prefix=package/", &tree])
        .stdout(Stdio::piped())
        .spawn()?;
    const LIMIT: u64 = 1024 * 1024 * 1024;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .unwrap()
        .take(LIMIT + 1)
        .read_to_end(&mut bytes);
    if bytes.len() as u64 > LIMIT || read.is_err() {
        let _ = child.kill();
        let _ = child.wait();
        read?;
        return Err(Error::other("EGITCHECKOUT: archive too large"));
    }
    if !child.wait()?.success() {
        return Err(Error::other("EGITCHECKOUT: archive failed"));
    }
    Ok(bytes)
}

#[derive(Clone, Debug)]
pub struct CommitMismatch {
    pub sha: String,
    pub head: String,
    pub message: String,
}

impl std::fmt::Display for CommitMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "EGITCHECKOUT: {}", self.message)
    }
}

impl std::error::Error for CommitMismatch {}

fn mismatch(sha: &str, head: &str) -> Error {
    let detail = CommitMismatch {
        sha: sha.into(),
        head: head.into(),
        message: format!("Commit mismatch: expected SHA {sha} and cloned HEAD {head}"),
    };
    Error::new(ErrorKind::InvalidData, detail)
}

/// Resolve only a bounded first-parent offset from an already pinned head.
/// No user-provided revision expression is passed to Git.
pub fn first_parent(remote: &str, sha: &str, offset: u16, offline: bool) -> Result<String> {
    first_parent_with(remote, sha, offset, offline, &[])
}

fn first_parent_with(
    remote: &str,
    sha: &str,
    offset: u16,
    offline: bool,
    submodules: &[(&str, &str)],
) -> Result<String> {
    if offset > 128 {
        return Err(Error::other("EGITPATHSPEC: git ancestry limit exceeded"));
    }
    let url = remote_url(remote, offline)?;
    let dir = tempfile::tempdir()?;
    fetch_tree(dir.path(), &url, sha, true, Some(offset + 1), submodules)?;
    let rev = format!("{sha}~{offset}^{{commit}}");
    let out = git(dir.path(), &url)?
        .args(["rev-parse", "--verify", &rev])
        .output()?;
    let ancestor = std::str::from_utf8(out.stdout.trim_ascii()).unwrap_or_default();
    if !out.status.success() || !valid_sha(ancestor) {
        return Err(Error::other("EGITPATHSPEC: no matching reference"));
    }
    Ok(ancestor.into())
}

fn fetch(dir: &std::path::Path, url: &url::Url, sha: &str, bare: bool, depth: u16) -> Result<()> {
    fetch_tree(dir, url, sha, bare, Some(depth), &[]).map(|_| ())
}

struct Gitlink {
    path: String,
    sha: String,
    remote: String,
}

fn fetch_tree(
    dir: &std::path::Path,
    url: &url::Url,
    sha: &str,
    bare: bool,
    depth: Option<u16>,
    submodules: &[(&str, &str)],
) -> Result<Vec<Gitlink>> {
    if !valid_sha(sha) {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "EGITCHECKOUT: full commit SHA required",
        ));
    }
    let run = |args: &[&str]| -> Result<Vec<u8>> {
        let out = git(dir, url)?.args(args).output()?;
        if !out.status.success() {
            return Err(Error::other(format!(
                "EGITCHECKOUT: git {} failed",
                args[0]
            )));
        }
        Ok(out.stdout)
    };
    let format = if sha.len() == 64 {
        "--object-format=sha256"
    } else {
        "--object-format=sha1"
    };
    let mut init = vec!["init", "--quiet", "--template=", format];
    if bare {
        init.push("--bare");
    }
    run(&init)?;
    let mut args = vec!["fetch", "--quiet"];
    let depth_arg = depth.map(|n| format!("--depth={n}"));
    if let Some(arg) = depth_arg.as_deref() {
        args.push(arg);
    }
    args.extend([
        "--no-tags",
        "--no-recurse-submodules",
        "--",
        url.as_str(),
        sha,
    ]);
    if let Err(error) = run(&args) {
        // Some Git versions treat a full hex branch name as an object ID
        // and reject it before updating FETCH_HEAD. Report the local branch
        // mismatch, but never use that branch to supply archive content.
        if url.scheme() == "file"
            && let Ok(refs) = crate::revs(url.as_str(), true)
            && let Some(branch) = refs.refs.get(&format!("refs/heads/{sha}"))
            && branch.sha != sha
        {
            return Err(mismatch(sha, &branch.sha));
        }
        return Err(error);
    }
    let head = run(&["rev-parse", "--verify", "FETCH_HEAD^{commit}"])?;
    if head.trim_ascii() != sha.as_bytes() {
        if let Ok(actual) = std::str::from_utf8(head.trim_ascii())
            && valid_sha(actual)
        {
            return Err(mismatch(sha, actual));
        }
        return Err(Error::new(
            ErrorKind::InvalidData,
            "EGITCHECKOUT: commit mismatch",
        ));
    }
    let files = run(&["ls-tree", "-r", "-z", sha])?;
    let mut links = Vec::new();
    for line in files.split(|b| *b == 0).filter(|line| !line.is_empty()) {
        let (info, path) = std::str::from_utf8(line)
            .ok()
            .and_then(|line| line.split_once('\t'))
            .ok_or_else(|| Error::other("EGITCHECKOUT: invalid tree entry"))?;
        if let Some(pin) = info.strip_prefix("160000 commit ")
            && let Some(&(_, remote)) = submodules.iter().find(|(name, _)| *name == path)
        {
            local::validate_link(path, pin, remote)?;
            links.push(Gitlink {
                path: path.into(),
                sha: pin.into(),
                remote: remote.into(),
            });
            continue;
        }
        if !(info.starts_with("100644 blob ") || info.starts_with("100755 blob "))
            || path
                .split('/')
                .any(|p| p.eq_ignore_ascii_case(".git") || p.eq_ignore_ascii_case("node_modules"))
        {
            return Err(Error::other(
                "ENOTSUP: git links, submodules and embedded dependencies are unsupported",
            ));
        }
    }
    Ok(links)
}

/// Check out a verified commit into an exclusively owned temporary repository.
/// The parent must already exist. No local templates, hooks, submodules,
/// replacement objects, or remote-selected branch names are consulted.
pub fn checkout(
    remote: &str,
    sha: &str,
    parent: &std::path::Path,
    offline: bool,
) -> Result<tempfile::TempDir> {
    let url = remote_url(remote, offline)?;
    let dir = tempfile::tempdir_in(std::path::absolute(parent)?)?;
    fetch(dir.path(), &url, sha, false, 1)?;
    checkout_tree(dir.path(), &url, sha)?;
    Ok(dir)
}

fn checkout_tree(dir: &std::path::Path, url: &url::Url, sha: &str) -> Result<()> {
    let status = git(dir, url)?
        .args([
            "checkout",
            "--quiet",
            "--detach",
            "--no-recurse-submodules",
            sha,
            "--",
        ])
        .stdout(Stdio::null())
        .status()?;
    if !status.success() {
        return Err(Error::other("EGITCHECKOUT: checkout failed"));
    }
    Ok(())
}

/// Resolve HEAD~offset in a trusted local repository. Replacement refs are
/// opt-in for this symbolic lookup only. Resolve them explicitly so checkout
/// still verifies the selected commit and validates its tree without rewrites.
pub fn checkout_local_ancestor(
    remote: &str,
    offset: u16,
    parent: &std::path::Path,
    options: crate::SpawnOptions,
) -> Result<tempfile::TempDir> {
    if offset > 128 {
        return Err(Error::other("EGITPATHSPEC: git ancestry limit exceeded"));
    }
    let refs = crate::revs(remote, true)?;
    let mut sha = refs
        .refs
        .get("HEAD")
        .filter(|doc| doc.raw_ref == "HEAD")
        .ok_or_else(|| Error::other("EGITPATHSPEC: missing HEAD"))?
        .sha
        .clone();
    let replacements = refs
        .refs
        .values()
        .any(|r| r.raw_ref.starts_with("refs/replace/"));
    if options.allow_replace && replacements {
        for step in 0..=offset {
            let mut depth = 0;
            loop {
                let key = format!("refs/replace/{sha}");
                let Some(doc) = refs.refs.get(&key).filter(|doc| doc.raw_ref == key) else {
                    break;
                };
                if depth == 5 {
                    return Err(Error::other("EGITPATHSPEC: replacement depth exceeded"));
                }
                sha.clone_from(&doc.sha);
                depth += 1;
            }
            if step < offset {
                sha = first_parent(remote, &sha, 1, true)?;
            }
        }
    } else if offset > 0 {
        sha = first_parent(remote, &sha, offset, true)?;
    }
    checkout(remote, &sha, parent, true)
}
