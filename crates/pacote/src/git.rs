//! GitFetcher subset from pacote/lib/git.js. Only immutable commit archives
//! are accepted. Git sources have no registry SRI per npm RFC 525.
use flate2::{Compression, write::GzEncoder};
use modpkg_config::Config;
use modpkg_git::{archive, revs, valid_sha, validate_remote};
use modpkg_npm_package_arg::{Kind, PackageSpec};
use modpkg_npm_pick_manifest::{Options, pick_manifest};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Error, Write},
    path::Path,
};

fn origin(spec: &PackageSpec) -> Result<String, String> {
    if spec.kind != Kind::Git || spec.git_subdir.is_some() {
        return Err("ENOTSUP: expected a git repository without subdirectory".into());
    }
    let raw = if let Some(host) = modpkg_hosted_git_info::from_url(&spec.raw_spec) {
        if host.auth.is_some() {
            return Err("EINVALIDGIT: credentials in repository URL".into());
        }
        host.render("https", true, true)
    } else {
        spec.fetch_spec
            .clone()
            .ok_or("EINVALIDGIT: missing repository URL")?
    };
    let url = validate_remote(&raw).map_err(|e| e.to_string())?;
    if url.scheme() == "file" && !spec.raw_spec.starts_with("git+file:///") {
        return Err("EINVALIDGIT: local repository requires an explicit file URL".into());
    }
    Ok(url.to_string())
}
fn pinned(resolved: &str) -> io::Result<(String, &str)> {
    let (repo, sha) = resolved
        .split_once('#')
        .filter(|(_, sha)| valid_sha(sha))
        .ok_or_else(|| Error::other("EGITCHECKOUT: expected a pinned git dependency"))?;
    let repo = modpkg_hosted_git_info::github_lock_remote(repo)
        .or_else(|| repo.strip_prefix("git+").map(str::to_owned))
        .ok_or_else(|| Error::other("EINVALIDGIT: expected a git URL"))?;
    if validate_remote(&repo)?.as_str() != repo {
        return Err(Error::other("EINVALIDGIT: non-canonical git URL"));
    }
    Ok((repo, sha))
}
pub fn matches_origin(spec: &PackageSpec, resolved: &str) -> bool {
    let Ok((repo, sha)) = pinned(resolved) else {
        return false;
    };
    origin(spec).is_ok_and(|expected| expected == repo)
        && spec
            .git_committish
            .as_deref()
            .filter(|s| valid_sha(s))
            .is_none_or(|pin| sha == pin)
}

pub fn resolve(c: &Config, spec: &PackageSpec) -> Result<String, String> {
    let remote = origin(spec)?;
    let committish = spec
        .git_committish
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("HEAD");
    if valid_sha(committish) {
        return Ok(format!("git+{remote}#{committish}"));
    }
    let refs = revs(&remote, c.offline()).map_err(|e| e.to_string())?;
    let doc = if let Some(range) = &spec.git_range {
        let mut pack = json!({"versions":{},"dist-tags":{}});
        for v in refs.versions.keys() {
            pack["versions"][v] = json!({"version":v});
        }
        for (k, v) in &refs.dist_tags {
            pack["dist-tags"][k] = json!(v);
        }
        let selected =
            pick_manifest(&pack, range, &Options::default()).map_err(|e| e.to_string())?;
        selected["version"]
            .as_str()
            .and_then(|v| refs.versions.get(v))
    } else {
        refs.refs.get(committish)
    }
    .ok_or("EGITPATHSPEC: no matching reference")?;
    Ok(format!("git+{remote}#{}", doc.sha))
}

fn fetch(c: &Config, resolved: &str) -> io::Result<(Vec<u8>, Value)> {
    let (repo, sha) = pinned(resolved)?;
    let data = archive(&repo, sha, c.offline())?;
    let mut writer = GzEncoder::new(Vec::new(), Compression::default());
    writer.write_all(&data)?;
    let bytes = writer.finish()?;
    let dir = tempfile::tempdir()?;
    super::extract(&bytes, dir.path())?;
    let mut pkg: Value = serde_json::from_slice(&fs::read(dir.path().join("package.json"))?)?;
    let invalid = || Error::other("EINVALIDPACKAGEDATA: git dependency requires name and version");
    let name = pkg["name"].as_str().ok_or_else(invalid)?;
    let version = pkg["version"].as_str().ok_or_else(invalid)?;
    if modpkg_npm_package_arg::resolve(Some(name), version, Path::new("."))
        .map_err(|_| invalid())?
        .kind
        != Kind::Version
    {
        return Err(invalid());
    }
    if !pkg["workspaces"].is_null()
        || pkg["scripts"].as_object().is_some_and(|scripts| {
            [
                "prepare",
                "prepack",
                "preinstall",
                "install",
                "postinstall",
                "build",
            ]
            .iter()
            .any(|s| scripts.contains_key(*s))
        })
        || dir.path().join("binding.gyp").exists()
    {
        return Err(Error::other(
            "ENOTSUP: git source requires unsupported package preparation",
        ));
    }
    let map = pkg.as_object_mut().ok_or_else(invalid)?;
    for k in [
        "link",
        "integrity",
        "inBundle",
        "dev",
        "devOptional",
        "optional",
        "peer",
        "extraneous",
        "_resolved",
        "_integrity",
    ] {
        map.shift_remove(k);
    }
    pkg["resolved"] = resolved.into();
    Ok((bytes, pkg))
}
/// Callers must gate local URLs on an explicit root dependency before fetching.
pub fn manifest(c: &Config, spec: &PackageSpec) -> Result<Value, String> {
    let resolved = resolve(c, spec)?;
    fetch(c, &resolved)
        .map(|(_, pkg)| pkg)
        .map_err(|e| e.to_string())
}
/// The caller must check the lock origin against the requested package.
pub fn tarball(c: &Config, resolved: &str) -> io::Result<Vec<u8>> {
    fetch(c, resolved).map(|(bytes, _)| bytes)
}
