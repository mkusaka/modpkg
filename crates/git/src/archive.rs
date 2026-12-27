//! Fetch a pinned object without creating a working tree or executing checkout hooks.
use crate::{
    revs::{git, remote_url},
    valid_sha,
};
use std::io::{Error, ErrorKind, Read, Result};
use std::process::Stdio;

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
    fetch(dir.path(), &url, sha, true)?;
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

fn fetch(dir: &std::path::Path, url: &url::Url, sha: &str, bare: bool) -> Result<()> {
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
    run(&[
        "fetch",
        "--quiet",
        "--depth=1",
        "--no-tags",
        "--no-recurse-submodules",
        "--",
        url.as_str(),
        sha,
    ])?;
    let head = run(&["rev-parse", "--verify", "FETCH_HEAD^{commit}"])?;
    if head.trim_ascii() != sha.as_bytes() {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "EGITCHECKOUT: commit mismatch",
        ));
    }
    let files = run(&["ls-tree", "-r", "-z", sha])?;
    for line in files.split(|b| *b == 0).filter(|line| !line.is_empty()) {
        let (info, path) = std::str::from_utf8(line)
            .ok()
            .and_then(|line| line.split_once('\t'))
            .ok_or_else(|| Error::other("EGITCHECKOUT: invalid tree entry"))?;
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
    Ok(())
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
    fetch(dir.path(), &url, sha, false)?;
    let status = git(dir.path(), &url)?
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
    Ok(dir)
}
