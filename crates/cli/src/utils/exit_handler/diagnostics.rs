//! Opt-in npm timing and debug records. Keep process arguments, child output
//! and registry response bodies out of the log metadata.
use super::error_message;
use modpkg_cli::log_file;
use modpkg_cli::timers::Timers;
use serde_json::json;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

// Scoped to one invocation on the dispatch thread. The listener forwards
// completed measurements only. All output still follows CLI log policy.
struct ArboristTimings {
    listener: modpkg_arborist::timing::Guard,
    events: mpsc::Receiver<(String, Duration)>,
}

impl ArboristTimings {
    fn listen() -> Self {
        let (send, events) = mpsc::channel();
        let listener = modpkg_arborist::timing::listen(move |name: &str, elapsed: Duration| {
            let _ = send.send((name.to_owned(), elapsed));
        });
        Self { listener, events }
    }
}

#[derive(Default)]
pub(super) struct Diagnostics {
    command: Option<String>,
    directory: Option<PathBuf>,
    timing: bool,
    arborist: Option<ArboristTimings>,
    retention: Option<isize>,
    info: bool,
    silly: bool,
}
impl Diagnostics {
    pub(super) fn configure(
        &mut self,
        args: &mut Vec<String>,
        end: usize,
        invocation: Option<&Path>,
        timers: &mut Timers,
    ) -> Result<(), String> {
        self.arborist = None;
        // Diagnostics are configured before command-specific npmrc loading.
        // A child npm process can inherit timing; CLI flags still win.
        self.timing = std::env::var("npm_config_timing")
            .or_else(|_| std::env::var("NPM_CONFIG_TIMING"))
            .is_ok_and(|value| value.trim() == "true");
        let mut directory = None;
        let mut cache = None;
        let mut dirs = Vec::new();
        // The library can finish a timed load without dispatching a command.
        let has_command = args.first().is_some_and(|arg| !arg.starts_with('-'));
        let command = args.first().map(String::as_str).unwrap_or_default();
        let hooks = matches!(command, "run" | "test" | "start" | "stop" | "restart" | "exec");
        let installs = matches!(command, "ci" | "install" | "update");
        let lifecycle = hooks || installs || matches!(command, "install-test" | "install-ci-test");
        let config_read = match args.first().map(String::as_str) {
            Some("get") => true,
            Some("config") => matches!(
                modpkg_cli::npx::first_positional(args.get(1..end).unwrap_or_default()),
                Some("get" | "ls" | "list")
            ),
            _ => false,
        };
        let mut i = usize::from(has_command);
        while i < end {
            let (flag, value) = args[i]
                .split_once('=')
                .map_or((args[i].as_str(), None), |(k, v)| (k, Some(v)));
            let from = i;
            i += 1;
            let mut take = || {
                if let Some(v) = value {
                    Some(v)
                } else if i < end {
                    i += 1;
                    Some(args[i - 1].as_str())
                } else {
                    None
                }
            };
            match flag {
                "--timing" | "--no-timing" => {
                    let enabled = match value {
                        None if i < end && matches!(args[i].as_str(), "true" | "false") => {
                            i += 1;
                            args[i - 1] == "true"
                        }
                        None | Some("true") => true,
                        Some("false") => false,
                        // Config reads keep the non-boolean as a positional.
                        Some(_) if config_read => true,
                        _ => return Err("EUSAGE: invalid timing value".into()),
                    };
                    self.timing = enabled == (flag == "--timing");
                    if lifecycle {
                        // Keep a single flag so a detached boolean cannot
                        // become an install request or script argument.
                        args[from] = format!("--timing={}", self.timing);
                        dirs.push(from + 1..i);
                        continue;
                    }
                    if config_read {
                        continue;
                    }
                }
                "--logs-dir" => {
                    directory = take()
                        .filter(|s| !s.is_empty() && !s.starts_with('-'))
                        .map(PathBuf::from);
                    if config_read {
                        continue;
                    }
                    if directory.is_none() {
                        return Err("EUSAGE: missing logs directory".into());
                    }
                }
                "--logs-max" => {
                    let limit = take().and_then(|s| s.parse::<isize>().ok());
                    // Config reads need the original operand for nopt number
                    // coercion and diagnostics. Only integer limits may prune logs.
                    if config_read {
                        self.retention = limit;
                        continue;
                    }
                    self.retention = Some(limit.ok_or("EUSAGE: invalid logs-max")?);
                    if lifecycle {
                        continue;
                    }
                }
                "--cache" => {
                    cache = take().map(PathBuf::from);
                    continue;
                }
                "--loglevel" => {
                    let level = take();
                    self.info = matches!(level, Some("silly" | "verbose" | "info"));
                    self.silly = level == Some("silly");
                    continue;
                }
                "--call" | "-c" | "--package" | "--registry" | "--script-shell" | "-w"
                | "--workspace" | "--prefix" | "--node-gyp" => {
                    take();
                    continue;
                }
                _ => continue,
            }
            dirs.push(from..i);
        }
        for range in dirs.into_iter().rev() {
            args.drain(range);
        }
        if self.timing && directory.is_none() {
            let cache = cache
                .or_else(|| {
                    std::env::var_os("npm_config_cache")
                        .or_else(|| std::env::var_os("NPM_CONFIG_CACHE"))
                        .map(PathBuf::from)
                })
                .or_else(|| {
                    if cfg!(windows) {
                        std::env::var_os("LOCALAPPDATA").map(|s| PathBuf::from(s).join("npm-cache"))
                    } else {
                        std::env::var_os("HOME").map(|s| PathBuf::from(s).join(".npm"))
                    }
                });
            directory = cache.map(|d| d.join("_logs"));
        }
        if let Some(dir) = directory {
            // nopt resolves path options against the invocation directory,
            // before --prefix selects a project. Keep timing and debug files
            // together even if the command already changed directories.
            let dir = match invocation {
                Some(root) if dir.is_relative() => root.join(dir),
                _ => dir,
            };
            let dir = modpkg_npm_package_arg::node_resolve(&dir).map_err(|e| e.to_string())?;
            self.directory = Some(dir);
            self.command = args
                .first()
                .filter(|s| has_command && !s.is_empty())
                .filter(|s| s.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'))
                .cloned();
            if self.timing {
                self.arborist = Some(ArboristTimings::listen());
                timers.start_from_origin("npm:load");
                timers.end("npm:load", |_, _| {});
                if let Some(command) = &self.command {
                    timers.start(&format!("command:{command}"));
                }
            }
        }
        Ok(())
    }

    pub(super) fn finish(
        &mut self,
        code: i32,
        error: Option<&str>,
        silent: bool,
        mut timers: Timers,
    ) {
        let log = |level: &str, text: &str| {
            if !silent && (level != "info" || self.info) && (level != "silly" || self.silly) {
                eprintln!("mod {level} {}", error_message::terminal(text));
            }
        };
        if let Some(ArboristTimings { listener, events }) = self.arborist.take() {
            drop(listener);
            for (name, elapsed) in events.try_iter() {
                timers.record(&name, elapsed.as_millis() as u64, log);
            }
        }
        if error.is_some()
            && let Some(limit) = self.retention.filter(|n| *n <= 0)
        {
            log(
                "error",
                &format!("Log files were not written due to the config logs-max={limit}"),
            );
        }
        let Some(dir) = &self.directory else { return };
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let prefix = format!("mod-{id}-{}", std::process::id());
        let mut logfiles = Vec::new();
        if self.command.as_deref() == Some("completion") {
            return;
        }
        let logs = log_file::LogFiles::new(dir, &prefix);
        if let Some(limit) = self.retention {
            logs.clean(
                limit.max(0) as usize,
                |path| fs::remove_file(path),
                |path, err| {
                    log(
                        "info",
                        &format!("logfile error removing log file {}: {err}", path.display()),
                    );
                },
            );
        }
        if self.retention.is_none_or(|limit| limit > 0) {
            let path = logs.path(0);
            let mut lines = Vec::new();
            if let Some(err) = error {
                let (key, message) = err.split_once(": ").unwrap_or(("", err));
                if key.starts_with('E')
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                {
                    lines.push(format!("error code {key}"));
                }
                let redacted = error_message::redact(message);
                lines.extend(redacted.lines().map(|line| format!("error {line}")));
                lines.push(format!(
                    "error A complete log of this run can be found in: {}",
                    path.display()
                ));
            }
            lines.push(format!("verbose exit {code}"));
            match logs.emit(&lines, &mut logfiles, write) {
                Ok(()) => {
                    if error.is_some() {
                        log(
                            "error",
                            &format!(
                                "A complete log of this run can be found in: {}",
                                path.display()
                            ),
                        );
                    }
                }
                Err(e) => log(
                    "error",
                    &format!(
                        "Log files were not written due to an error writing to the directory {}: {e}",
                        dir.display()
                    ),
                ),
            }
        }
        if self.timing {
            if error.is_none()
                && let Some(command) = &self.command
            {
                timers.end(&format!("command:{command}"), log);
            }
            let metadata = json!({
                "command": self.command.iter().collect::<Vec<_>>(),
                "version": env!("CARGO_PKG_VERSION"),
                "logfiles": logfiles,
            });
            let path = dir.join(format!("{prefix}-timing.json"));
            timers.finish(metadata, Some(&path), write, log);
        }
    }
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap();
    if parent.is_symlink() {
        return Err(io::Error::other("Unexpected logs directory link"));
    }
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.persist_noclobber(path)?;
    Ok(())
}
