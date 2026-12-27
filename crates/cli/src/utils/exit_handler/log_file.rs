//! npm/cli lib/utils/log-file.js. Retention never includes npm's own files.
#[path = "log_stream.rs"]
mod stream;
use std::{
    fs, io,
    path::{Path, PathBuf},
};
pub use stream::LogStream;

pub struct LogFiles<'a> {
    directory: &'a Path,
    prefix: &'a str,
    per_file: usize,
    max_files: usize,
}

impl<'a> LogFiles<'a> {
    pub fn new(directory: &'a Path, prefix: &'a str) -> Self {
        Self {
            directory,
            prefix,
            per_file: 50_000,
            max_files: 5,
        }
    }

    pub fn path(&self, index: usize) -> PathBuf {
        let width = self.max_files.to_string().len();
        self.directory
            .join(format!("{}-debug-{index:0width$}.log", self.prefix))
    }

    /// A failed stream ends rotation, even when earlier files succeeded.
    pub fn emit(
        &self,
        lines: &[String],
        files: &mut Vec<PathBuf>,
        mut write: impl FnMut(&Path, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        use std::fmt::Write;
        let eol = if cfg!(windows) { "\r\n" } else { "\n" };
        for (part, group) in lines.chunks(self.per_file).take(self.max_files).enumerate() {
            let mut bytes = String::new();
            for (index, line) in group.iter().enumerate() {
                let i = part * self.per_file + index;
                for text in line.lines() {
                    write!(bytes, "{i} {text}{eol}").unwrap();
                }
            }
            let path = self.path(part);
            write(&path, bytes.as_bytes())?;
            files.push(path);
        }
        Ok(())
    }

    /// Keep the newest max historical logs in addition to this process's files.
    /// Only consider complete mod names, never symlinks or subdirectories.
    pub fn clean(
        &self,
        max: usize,
        mut remove: impl FnMut(&Path) -> io::Result<()>,
        mut warn: impl FnMut(&Path, io::Error),
    ) {
        if self.directory.is_symlink() {
            return;
        }
        let Ok(entries) = fs::read_dir(self.directory) else {
            return;
        };
        let width = self.max_files.to_string().len();
        let mut old = Vec::new();
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some((prefix, index)) = name.strip_suffix(".log").and_then(|name| {
                name.split_once("-debug-")
                    .or_else(|| name.strip_suffix("-debug").map(|prefix| (prefix, "0")))
            }) else {
                continue;
            };
            if prefix == self.prefix {
                continue;
            }
            let Some((timestamp, pid)) =
                prefix.strip_prefix("mod-").and_then(|s| s.split_once('-'))
            else {
                continue;
            };
            if timestamp.len() != 19
                || pid.len() > 10
                || (index.len() != width && index != "0")
                || [timestamp, pid, index]
                    .into_iter()
                    .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
            {
                continue;
            }
            old.push(entry.path());
        }
        old.sort_unstable();
        for path in old.iter().take(old.len().saturating_sub(max)) {
            if let Err(e) = remove(path) {
                warn(path, e);
            }
        }
    }
}
