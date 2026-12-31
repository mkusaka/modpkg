//! Restricted subset of @npmcli/git/lib/{opts,spawn,revs}.js.
use crate::{GitFailure, RetryEvent, RetryOptions, RetryPolicy, Revs, lines_to_revs};
use std::{
    io::{Error, ErrorKind, Result},
    process::{Command, Stdio},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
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
pub(crate) fn git(path: &std::path::Path, url: &Url) -> Result<Command> {
    command_for(path, url, &["--no-replace-objects"])
}

fn command_for(path: &std::path::Path, url: &Url, args: &[&str]) -> Result<Command> {
    command_with_binary(path, url, args, crate::GitBinary::Auto)
}

fn command_with_binary(
    path: &std::path::Path,
    url: &Url,
    args: &[&str],
    binary: crate::GitBinary<'_>,
) -> Result<Command> {
    // Run outside the caller's repository and disallow URL rewrites, prompts,
    // redirects and arbitrary transport helpers from ambient configuration.
    let exe = crate::which(binary)
        .map_err(|err| Error::new(ErrorKind::NotFound, format!("ENOGIT: {err}")))?;
    let mut command = Command::new(exe);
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
    let rest = if let Some(rest) = args.strip_prefix(&["--no-replace-objects"]) {
        command.arg("--no-replace-objects");
        rest
    } else {
        args
    };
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
        .args(rest)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    Ok(command)
}

/// Run trusted, application-supplied Git arguments in a disposable directory.
/// Never pass package data as command options. Remote operations use revs and checkout.
pub fn spawn(args: &[&str]) -> Result<Vec<u8>> {
    spawn_with_options(args, SpawnOptions::default())
}

#[derive(Default, Clone, Copy)]
pub struct SpawnOptions {
    pub allow_replace: bool,
}

impl SpawnOptions {
    pub fn arguments<'a>(self, args: &[&'a str]) -> Vec<&'a str> {
        let mut result = Vec::with_capacity(args.len() + 1);
        if !self.allow_replace && !args.starts_with(&["--no-replace-objects"]) {
            result.push("--no-replace-objects");
        }
        result.extend_from_slice(args);
        result
    }
}

/// Only for application-supplied arguments. Pin verification never opts in.
pub fn spawn_with_options(args: &[&str], options: SpawnOptions) -> Result<Vec<u8>> {
    spawn_with_retry(args, options, &RetryOptions::default(), |_| {})
}

pub fn spawn_with_retry(
    args: &[&str],
    options: SpawnOptions,
    retry: &RetryOptions,
    observe: impl FnMut(RetryEvent),
) -> Result<Vec<u8>> {
    spawn_configured(args, options, crate::GitBinary::Auto, retry, observe)
}

/// The binary selector comes from the embedding caller, never repository data.
pub fn spawn_configured(
    args: &[&str],
    options: SpawnOptions,
    binary: crate::GitBinary<'_>,
    retry: &RetryOptions,
    observe: impl FnMut(RetryEvent),
) -> Result<Vec<u8>> {
    let dir = tempfile::tempdir()?;
    let url =
        Url::from_directory_path(dir.path()).map_err(|_| Error::other("EGIT: invalid path"))?;
    let mut command = command_with_binary(dir.path(), &url, &options.arguments(args), binary)?;
    command.env("GIT_ALLOW_PROTOCOL", "");
    run_git_with(command, retry, observe)
}

pub fn revs(remote: &str, offline: bool) -> Result<Revs> {
    let url = remote_url(remote, offline)?;
    let dir = tempfile::tempdir()?;
    let mut command = git(dir.path(), &url)?;
    command.args(["ls-remote", "--", url.as_str()]);
    let stdout = run_git(command)?;
    Ok(lines_to_revs(&String::from_utf8_lossy(&stdout)))
}

fn run_git(command: Command) -> Result<Vec<u8>> {
    run_git_with(command, &RetryOptions::default(), |_| {})
}

fn run_git_with(
    mut command: Command,
    options: &RetryOptions,
    observe: impl FnMut(RetryEvent),
) -> Result<Vec<u8>> {
    command.stderr(Stdio::piped());
    retry(
        || {
            let output = command.output()?;
            Ok(if output.status.success() {
                Ok(output.stdout)
            } else {
                Err(GitFailure::new(&command, output))
            })
        },
        std::thread::sleep,
        options.policy(),
        observe,
    )
}

fn retry<T>(
    mut run: impl FnMut() -> Result<std::result::Result<T, GitFailure>>,
    mut wait: impl FnMut(Duration),
    policy: RetryPolicy,
    mut observe: impl FnMut(RetryEvent),
) -> Result<T> {
    // @gar/promise-retry validates the interval even with no retries.
    if policy.min_timeout > policy.max_timeout {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "minTimeout is greater than maxTimeout",
        ));
    }
    let mut attempt = 1;
    loop {
        match run()? {
            Ok(data) => return Ok(data),
            Err(e) if e.kind.should_retry(attempt) && attempt <= policy.retries => {
                wait(policy.delay(attempt));
                attempt += 1;
                observe(RetryEvent { attempt });
            }
            Err(e) => return Err(Error::other(e)),
        }
    }
}

/// Keep successful reference lookups private to one install. A forced
/// refresh updates the same cache, including after local repository edits.
#[derive(Default)]
pub struct RevCache {
    entries: indexmap::IndexMap<Url, (Instant, Arc<Revs>)>,
}
impl RevCache {
    pub fn get(&mut self, remote: &str, offline: bool, refresh: bool) -> Result<Arc<Revs>> {
        let url = remote_url(remote, offline)?;
        if !refresh
            && let Some((when, value)) = self.entries.shift_remove(&url)
            && when.elapsed() < Duration::from_secs(300)
        {
            self.entries.insert(url, (when, Arc::clone(&value)));
            return Ok(value);
        }
        let result = Arc::new(revs(url.as_str(), offline)?);
        self.entries.shift_remove(&url);
        if self.entries.len() >= 100 {
            self.entries.shift_remove_index(0);
        }
        self.entries
            .insert(url, (Instant::now(), Arc::clone(&result)));
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GitError;
    // npm/cli 7acc3775 @npmcli/git/lib/spawn.js forwards both forms
    // to @gar/promise-retry v1.0.3 before invoking the command.
    #[test]
    fn invalid_retry_intervals_do_not_start_git() {
        let direct = RetryPolicy {
            retries: 0,
            min_timeout: Duration::from_millis(11),
            max_timeout: Duration::from_millis(10),
            ..Default::default()
        };
        let namespaced = RetryOptions {
            fetch_retry_mintimeout: Some(11),
            fetch_retry_maxtimeout: Some(10),
            ..Default::default()
        };
        for policy in [direct, namespaced.policy()] {
            let error = retry::<()>(
                || panic!("unexpected git invocation"),
                |_| panic!("unexpected delay"),
                policy,
                |_| panic!("unexpected retry"),
            )
            .unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput);
            assert_eq!(error.to_string(), "minTimeout is greater than maxTimeout");
        }
    }

    #[test]
    fn retry_transient_failures_only() {
        for failure in [GitError::Unknown, GitError::Pathspec, GitError::Connection] {
            let mut count = 0;
            let mut waits = vec![];
            let result = retry::<()>(
                || {
                    count += 1;
                    Ok(Err(GitFailure {
                        kind: failure,
                        command: "git".into(),
                        args: vec![],
                        output: std::process::Output {
                            status: std::process::ExitStatus::default(),
                            stdout: vec![],
                            stderr: vec![],
                        },
                    }))
                },
                |delay| waits.push(delay.as_secs()),
                RetryPolicy::default(),
                |_| {},
            );
            let err = result.unwrap_err();
            assert_eq!(
                err.get_ref()
                    .unwrap()
                    .downcast_ref::<GitFailure>()
                    .unwrap()
                    .kind,
                failure
            );
            if failure == GitError::Connection {
                assert_eq!(count, 3);
                assert_eq!(waits, [1, 10]);
            } else {
                assert_eq!(count, 1);
                assert!(waits.is_empty());
            }
        }
    }

    // npm/git test/spawn.js:78 replaces Git with a local failing process.
    fn transient_error(options: RetryOptions) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("transient-error.js");
        std::fs::write(
            &file,
            "process.stderr.write('Connection timed out'); process.exitCode = 1",
        )
        .unwrap();
        let policy = options.policy();
        assert_eq!(policy.delay(1), Duration::from_millis(1));
        assert_eq!(policy.delay(2), Duration::from_millis(1));
        assert_eq!(policy.max_timeout, Duration::from_secs(1));
        let mut command = Command::new("node");
        let label = file.to_str().unwrap();
        let args = SpawnOptions {
            allow_replace: true,
        }
        .arguments(&[label]);
        command.current_dir(dir.path()).args(args);
        let mut logs = Vec::new();
        let err =
            run_git_with(command, &options, |event| logs.push(event.log_entry(label))).unwrap_err();
        let failure = err.get_ref().unwrap().downcast_ref::<GitFailure>().unwrap();
        assert_eq!(failure.kind, GitError::Connection);
        assert_eq!(failure.command, "node");
        assert_eq!(failure.args, [label]);
        assert_eq!(failure.output.status.code(), Some(1));
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(failure.output.status.signal(), None);
        }
        assert!(failure.output.stdout.is_empty());
        assert_eq!(failure.output.stderr.as_slice(), b"Connection timed out");
        assert_eq!(failure.kind.to_string(), "A git connection error occurred");
        assert_eq!(
            logs,
            [2, 3].map(|n| (
                "silly",
                "git",
                format!("Retrying git command: {label} attempt # {n}")
            ))
        );
    }

    #[test]
    fn one_retry_object() {
        transient_error(RetryOptions {
            retry: Some(RetryPolicy {
                retries: 2,
                factor: 1,
                min_timeout: Duration::from_millis(1),
                max_timeout: Duration::from_secs(1),
            }),
            ..Default::default()
        });
    }

    #[test]
    fn namespaced_retry_options() {
        transient_error(RetryOptions {
            fetch_retries: Some(2),
            fetch_retry_factor: Some(1),
            fetch_retry_maxtimeout: Some(1000),
            fetch_retry_mintimeout: Some(1),
            ..Default::default()
        });
    }
}
