//! Restricted subset of @npmcli/git/lib/{opts,spawn,revs}.js.
use crate::{Revs, lines_to_revs};
use std::{
    io::{Error, ErrorKind, Result},
    process::{Command, Stdio},
};
use url::Url;

pub fn validate_remote(raw: &str) -> Result<Url> {
    let invalid = || {
        Error::new(
            ErrorKind::InvalidInput,
            "EINVALIDGIT: expected a local file or public HTTPS repository URL",
        )
    };
    let url = Url::parse(raw).map_err(|_| invalid())?;
    if raw.chars().any(char::is_control)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    match url.scheme() {
        "https" if url.host_str().is_some() => Ok(url),
        "file"
            if url.host_str().is_none()
                && url.to_file_path().is_ok_and(|p| p.is_absolute())
                && !url.path().starts_with("//") =>
        {
            Ok(url)
        }
        _ => Err(invalid()),
    }
}

pub(crate) fn remote_url(remote: &str, offline: bool) -> Result<Url> {
    let url = validate_remote(remote)?;
    if offline && url.scheme() != "file" {
        return Err(Error::new(
            ErrorKind::NotFound,
            "ENOTCACHED: git reference unavailable offline",
        ));
    }
    Ok(url)
}
pub(crate) fn git(path: &std::path::Path, url: &Url) -> Command {
    // Run outside the caller's repository and disallow URL rewrites, prompts,
    // redirects and arbitrary transport helpers from ambient configuration.
    let mut command = Command::new("git");
    command.current_dir(path).env_clear();
    for key in ["PATH", "SystemRoot", "WINDIR", "TMP", "TEMP", "TMPDIR"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    if url.scheme() == "https" {
        for key in [
            "HTTPS_PROXY",
            "https_proxy",
            "NO_PROXY",
            "no_proxy",
            "GIT_SSL_CAINFO",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
    }
    command
        .env("HOME", path)
        .env("GIT_CONFIG_GLOBAL", path.join("empty-config"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CEILING_DIRECTORIES", path.parent().unwrap_or(path))
        .env("GIT_ALLOW_PROTOCOL", url.scheme())
        .args([
            "-c",
            "http.followRedirects=false",
            "-c",
            "credential.helper=",
            "-c",
            "http.lowSpeedLimit=1",
            "-c",
            "http.lowSpeedTime=30",
            "-c",
            "fetch.fsckObjects=true",
            "-c",
            "transfer.fsckObjects=true",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    command
}
pub fn revs(remote: &str, offline: bool) -> Result<Revs> {
    let url = remote_url(remote, offline)?;
    let dir = tempfile::tempdir()?;
    let output = git(dir.path(), &url)
        .args(["ls-remote", "--", url.as_str()])
        .output()?;
    if !output.status.success() {
        return Err(Error::other("EGIT: unable to list remote references"));
    }
    Ok(lines_to_revs(&String::from_utf8_lossy(&output.stdout)))
}
