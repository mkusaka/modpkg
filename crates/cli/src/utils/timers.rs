//! Per-invocation timers from npm/cli lib/utils/timers.js.
//! Keep elapsed time monotonic and avoid global event listeners.
use serde_json::{Value, json};
use std::{collections::BTreeMap, io, path::Path, time::Instant};

pub struct Timers {
    origin: Instant,
    running: BTreeMap<String, u64>,
    completed: BTreeMap<String, u64>,
    listening: bool,
}

impl Default for Timers {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
            running: BTreeMap::new(),
            completed: BTreeMap::new(),
            listening: true,
        }
    }
}

impl Timers {
    fn elapsed(&self) -> u64 {
        self.origin.elapsed().as_millis() as u64
    }

    pub fn off(&mut self) {
        self.listening = false;
    }

    pub fn start(&mut self, name: &str) {
        if self.listening {
            let start = self.elapsed();
            self.running.insert(name.into(), start);
        }
    }

    /// Start a timer retroactively when loading the timing setting itself.
    pub fn start_from_origin(&mut self, name: &str) {
        if self.listening {
            self.running.insert(name.into(), 0);
        }
    }

    pub fn end(&mut self, name: &str, mut log: impl FnMut(&str, &str)) {
        if !self.listening {
            return;
        }
        if let Some(start) = self.running.remove(name) {
            let ms = self.elapsed().saturating_sub(start);
            self.record(name, ms, log);
        } else {
            let message = format!("timing Tried to end timer that doesn't exist: {name}");
            log("silly", &message);
        }
    }

    /// Completed phases reported by an external monotonic clock use the
    /// same log and last-value semantics as timers started by the CLI.
    pub fn record(&mut self, name: &str, ms: u64, mut log: impl FnMut(&str, &str)) {
        if self.listening {
            self.completed.insert(name.into(), ms);
            log("timing", &format!("{name} Completed in {ms}ms"));
        }
    }

    /// File errors are warnings and must never replace a command's status.
    /// The caller owns directory creation and atomic publication.
    pub fn finish(
        mut self,
        metadata: Value,
        file: Option<&Path>,
        write: impl FnOnce(&Path, &[u8]) -> io::Result<()>,
        mut log: impl FnMut(&str, &str),
    ) {
        self.start_from_origin("npm");
        self.end("npm", &mut log);
        let Some(&end) = self.completed.get("npm") else {
            return;
        };
        let mut unfinished = json!({});
        for (name, start) in self.running {
            log("silly", &format!("unfinished npm timer {name} {start}"));
            unfinished[name] = json!([start, end]);
        }
        let Some(path) = file else { return };
        let data = json!({
            "metadata": metadata,
            "timers": self.completed,
            "unfinishedTimers": unfinished,
        });
        let mut bytes = data.to_string().into_bytes();
        bytes.push(b'\n');
        match write(path, &bytes) {
            Ok(()) => {
                let message = format!("timing Timing info written to: {}", path.display());
                log("info", &message);
            }
            Err(err) => {
                let message = format!("timing could not write timing file: {err}");
                log("warn", &message);
            }
        }
    }
}
