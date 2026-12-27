//! Opt-in npm timing and debug records. Keep process arguments, child output
//! and registry response bodies out of the log metadata.
use super::error_message;
#[path = "log_file.rs"]
mod log_file;
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

pub(super) struct Diagnostics {
    started: Instant,
    loaded: u64,
    command: Option<String>,
    directory: Option<PathBuf>,
    timing: bool,
    retention: Option<usize>,
    info: bool,
}
impl Default for Diagnostics {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            loaded: 0,
            command: None,
            directory: None,
            timing: false,
            retention: None,
            info: false,
        }
    }
}
impl Diagnostics {
    fn elapsed(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    pub(super) fn configure(&mut self, args: &mut Vec<String>, end: usize) -> Result<(), String> {
        let mut directory = None;
        let mut cache = None;
        let mut dirs = Vec::new();
        let mut i = 1;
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
                        None | Some("true") => true,
                        Some("false") => false,
                        _ => return Err("EUSAGE: invalid timing value".into()),
                    };
                    self.timing = enabled == (flag == "--timing");
                }
                "--logs-dir" => {
                    directory = Some(PathBuf::from(
                        take()
                            .filter(|s| !s.is_empty() && !s.starts_with('-'))
                            .ok_or("EUSAGE: missing logs directory")?,
                    ))
                }
                "--logs-max" => {
                    let limit = take()
                        .and_then(|s| s.parse::<isize>().ok())
                        .ok_or("EUSAGE: invalid logs-max")?;
                    self.retention = Some(limit.max(0) as usize);
                }
                "--cache" => {
                    cache = take().map(PathBuf::from);
                    continue;
                }
                "--loglevel" => {
                    self.info = matches!(take(), Some("silly" | "verbose" | "info"));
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
                .or_else(|| std::env::var_os("npm_config_cache").map(PathBuf::from))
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
            self.directory = Some(std::path::absolute(dir).map_err(|e| e.to_string())?);
            self.command = args
                .first()
                .filter(|s| s.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'))
                .cloned();
            self.loaded = self.elapsed();
        }
        Ok(())
    }

    pub(super) fn finish(&self, code: i32, error: Option<&str>, silent: bool) {
        let log = |level: &str, text: &str| {
            if !silent && (level != "info" || self.info) {
                eprintln!("mod {level} {}", error_message::terminal(text));
            }
        };
        if error.is_some() && self.retention == Some(0) {
            log(
                "error",
                "Log files were not written due to the config logs-max=0",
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
                limit,
                |path| fs::remove_file(path),
                |path, err| {
                    log(
                        "info",
                        &format!("logfile error removing log file {}: {err}", path.display()),
                    );
                },
            );
        }
        if self.retention != Some(0) {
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
            let total = self.elapsed();
            let mut timers = json!({"npm:load":self.loaded,"npm":total});
            let mut unfinished = json!({});
            if let Some(command) = &self.command {
                let key = format!("command:{command}");
                if error.is_none() {
                    timers[key] = Value::from(total.saturating_sub(self.loaded));
                } else {
                    unfinished[key] = json!([self.loaded, total]);
                }
            }
            let data = json!({"metadata":{"command":self.command.iter().collect::<Vec<_>>(),"version":env!("CARGO_PKG_VERSION"),"logfiles":logfiles},"timers":timers,"unfinishedTimers":unfinished});
            let path = dir.join(format!("{prefix}-timing.json"));
            match write(&path, data.to_string().as_bytes()) {
                Ok(()) => log(
                    "info",
                    &format!("timing Timing info written to: {}", path.display()),
                ),
                Err(e) => log("warn", &format!("timing could not write timing file: {e}")),
            }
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
