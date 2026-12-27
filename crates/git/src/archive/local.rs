//! Local clone modes from npm/git/lib/clone.js. Never infer permissions from
//! .gitmodules. Library callers must authorize every local gitlink explicitly.
use super::{checkout_tree, fetch_tree, first_parent_with, remote_url, valid_sha};
use std::{
    fs,
    io::{Error, Result},
    path::Path,
};

#[derive(Default)]
pub struct LocalCloneOptions<'a> {
    pub shallow: bool,
    /// Top-level directory name and trusted file URL for each allowed gitlink.
    pub submodules: &'a [(&'a str, &'a str)],
}

pub(super) fn validate_link(path: &str, sha: &str, remote: &str) -> Result<()> {
    if !valid_sha(sha)
        || path.is_empty()
        || path.starts_with('.')
        || path.ends_with('.')
        || path.eq_ignore_ascii_case("node_modules")
        || !path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
    {
        return Err(Error::other("ENOTSUP: invalid local gitlink"));
    }
    remote_url(remote, true)?;
    Ok(())
}

fn select(remote: &str, reference: &str, links: &[(&str, &str)]) -> Result<String> {
    let missing = || Error::other("EGITPATHSPEC: no matching reference");
    let base = reference.trim_end_matches('^');
    let offset = u16::try_from(reference.len() - base.len()).map_err(|_| missing())?;
    let sha = if valid_sha(base) {
        base.to_owned()
    } else {
        let refs = crate::revs(remote, true)?;
        if let Some(range) = base.strip_prefix("semver:") {
            let versions: Vec<_> = refs.versions.keys().map(String::as_str).collect();
            let version =
                modpkg_node_semver::max_satisfying(&versions, range).ok_or_else(missing)?;
            refs.versions[version].sha.clone()
        } else {
            refs.refs.get(base).ok_or_else(missing)?.sha.clone()
        }
    };
    if offset == 0 {
        Ok(sha)
    } else {
        first_parent_with(remote, &sha, offset, true, links)
    }
}

/// Resolve a local symbolic reference, then check out its verified commit.
/// The main checkout and all explicitly permitted gitlinks share a temporary
/// lifetime. Nested gitlinks and network transports are rejected.
pub fn clone_local(
    remote: &str,
    reference: Option<&str>,
    parent: &Path,
    options: &LocalCloneOptions<'_>,
) -> Result<tempfile::TempDir> {
    let url = remote_url(remote, true)?;
    let reference = reference.filter(|s| !s.is_empty()).unwrap_or("HEAD");
    let sha = select(remote, reference, options.submodules)?;
    let dir = tempfile::tempdir_in(std::path::absolute(parent)?)?;
    let depth = options.shallow.then_some(1);
    let links = fetch_tree(dir.path(), &url, &sha, false, depth, options.submodules)?;
    checkout_tree(dir.path(), &url, &sha)?;
    for link in links {
        let sub = remote_url(&link.remote, true)?;
        let dest = dir.path().join(&link.path);
        if let Err(e) = fs::create_dir(&dest)
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(e);
        }
        if !dest.symlink_metadata()?.is_dir() || fs::read_dir(&dest)?.next().is_some() {
            return Err(Error::other("EGITCHECKOUT: expected an empty gitlink"));
        }
        fetch_tree(&dest, &sub, &link.sha, false, depth, &[])?;
        checkout_tree(&dest, &sub, &link.sha)?;
    }
    Ok(dir)
}
