//! Incremental debug events for callers that need a log before process exit.
//! Batch diagnostics retain their atomic publication path.
use super::LogFiles;
use crate::error_message::terminal;
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
};

pub struct LogStream<'a> {
    logs: LogFiles<'a>,
    files: Vec<PathBuf>,
    pending: Option<Vec<String>>,
    output: Option<fs::File>,
    count: usize,
    total: usize,
}

impl<'a> LogStream<'a> {
    pub fn new(mut logs: LogFiles<'a>, per_file: usize, max_files: usize) -> Self {
        logs.per_file = per_file.max(1);
        logs.max_files = max_files;
        Self {
            logs,
            files: Vec::new(),
            pending: Some(Vec::new()),
            output: None,
            count: 0,
            total: 0,
        }
    }

    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    pub fn off(&mut self) {
        self.pending = None;
        self.output = None;
    }

    fn open(&mut self) -> io::Result<()> {
        let dir = self.logs.directory;
        let path = self.logs.path(self.files.len());
        if dir.is_symlink() || path.parent() != Some(dir) {
            return Err(io::Error::other("invalid log path"));
        }
        fs::create_dir_all(dir)?;
        let file = tempfile::NamedTempFile::new_in(dir)?;
        self.output = Some(file.persist_noclobber(&path).map_err(|e| e.error)?);
        self.files.push(path);
        self.count = 0;
        Ok(())
    }

    pub fn load(&mut self, max: usize) -> io::Result<()> {
        let Some(pending) = self.pending.take() else {
            return Ok(());
        };
        if max > 0 && self.logs.max_files > 0 {
            self.open()?;
            for event in pending {
                self.write_event(&event)?;
            }
            let prefix = self.logs.directory.join(self.logs.prefix);
            let settings = format!("logs-max:{max} dir:{}-", prefix.display());
            self.log("verbose", "logfile", &settings)?;
            let path = self.files[0].display().to_string();
            self.log("verbose", "logfile", &path)?;
        }
        self.logs
            .clean(max, |path| fs::remove_file(path), |_, _| {});
        self.log("silly", "logfile", "done cleaning log files")
    }

    pub fn log(&mut self, level: &str, title: &str, message: &str) -> io::Result<()> {
        let off = self.pending.is_none() && self.output.is_none();
        if off || matches!(level, "pause" | "resume") {
            return Ok(());
        }
        let prefix = if title.is_empty() {
            level.to_owned()
        } else {
            format!("{level} {title}")
        };
        let mut event = String::new();
        let eol = if cfg!(windows) { "\r\n" } else { "\n" };
        for line in message.split('\n') {
            event.push_str(&prefix);
            if !line.is_empty() {
                event.push(' ');
                event.push_str(line.trim_end_matches('\r'));
            }
            event.push_str(eol);
        }
        let event = terminal(&event);
        if let Some(pending) = &mut self.pending {
            pending.push(event.into_owned());
            return Ok(());
        }
        self.write_event(&event)
    }

    fn write_event(&mut self, event: &str) -> io::Result<()> {
        let Some(file) = self.output.as_mut() else {
            return Ok(());
        };
        let eol = if cfg!(windows) { "\r\n" } else { "\n" };
        for line in event.lines() {
            if let Err(err) = write!(file, "{} {line}{eol}", self.total) {
                self.off();
                return Err(err);
            }
        }
        self.total += 1;
        self.count += 1;
        if self.count >= self.logs.per_file {
            self.output = None;
            if self.files.len() < self.logs.max_files {
                self.open()?;
            }
        }
        Ok(())
    }
}
