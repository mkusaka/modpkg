//! Programmatic command loading and path selection from npm/cli lib/npm.js.
//! A session owns its mutable CLI config, invocation arguments and timers.
//! Command dispatch is supplied by the host. No process globals are changed.
#[path = "runtime.rs"]
mod runtime;
pub use runtime::Runtime;

use crate::timers::Timers;
use modpkg_config::ConfigLoader;
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    io,
    path::{Component, Path, PathBuf},
    time::Instant,
};

pub const USAGE: &str = "\nUsage:\n  mod <command> [options]\n  mod help <command>";

pub struct Paths {
    pub prefix: PathBuf,
    pub bin: PathBuf,
    pub dir: PathBuf,
}

impl Paths {
    /// Like path.resolve, this works even when the directory is absent.
    pub fn new(cwd: &Path, prefix: &Path, global: bool, windows: bool) -> Self {
        let mut prefix_path = PathBuf::new();
        for component in cwd.join(prefix).components() {
            match component {
                Component::ParentDir => {
                    prefix_path.pop();
                }
                Component::CurDir => {}
                part => prefix_path.push(part),
            }
        }
        let dir = if global && !windows {
            prefix_path.join("lib/node_modules")
        } else {
            prefix_path.join("node_modules")
        };
        let bin = match (global, windows) {
            (false, _) => dir.join(".bin"),
            (true, true) => prefix_path.clone(),
            (true, false) => prefix_path.join("bin"),
        };
        Self {
            prefix: prefix_path,
            bin,
            dir,
        }
    }
}

pub struct Npm {
    pub config: ConfigLoader,
    pub started: Instant,
    pub argv: Vec<String>,
    pub command: Option<String>,
    pub version: &'static str,
    timers: Timers,
    title: String,
}

impl Npm {
    /// Compatibility getter from npm.js. The installer's lock writer resolves
    /// its format independently from the existing lock and explicit flags.
    pub const LOCKFILE_VERSION: u8 = 2;

    pub fn new(config: ConfigLoader) -> Self {
        Self {
            config,
            started: Instant::now(),
            argv: Vec::new(),
            command: None,
            version: env!("CARGO_PKG_VERSION"),
            timers: Timers::default(),
            title: "npm".into(),
        }
    }

    pub fn loaded(&self) -> bool {
        self.config.loaded()
    }

    pub fn load(
        &mut self,
        cli: &BTreeMap<String, String>,
        log: impl FnMut(&str, &str),
    ) -> io::Result<()> {
        self.load_with(|config| config.load(cli, None), log)
    }

    fn load_with(
        &mut self,
        load: impl FnOnce(&mut ConfigLoader) -> io::Result<()>,
        mut log: impl FnMut(&str, &str),
    ) -> io::Result<()> {
        self.timers.start("npm:load");
        let result = load(&mut self.config);
        // Record elapsed time even when the display is silent. Emit the
        // completion event only when timing output was explicitly enabled.
        let level = self.config.get("loglevel").ok().flatten();
        let silent = level == Some("silent");
        let timing = self.config.get("timing").ok().flatten() == Some("true");
        if matches!(level, Some("info" | "verbose" | "silly")) {
            log("info", &format!("using npm@{}", self.version));
        }
        self.timers.end("npm:load", |level, message| {
            if timing && !silent {
                log(level, message);
            }
        });
        result?;
        if !silent && self.force()? {
            log("warn", "using --force Recommended protections disabled.");
        }
        Ok(())
    }

    pub fn force(&self) -> io::Result<bool> {
        Ok(self.config.get("force")? == Some("true"))
    }

    pub fn cache(&self) -> io::Result<PathBuf> {
        self.config
            .get("cache")?
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::other("missing cache path"))
    }

    pub fn flat_options(&self, now_millis: i64) -> io::Result<Map<String, Value>> {
        Ok(self.config.config()?.flat_at(now_millis))
    }

    /// Runtime-aware npm.flatOptions. The config version in the user agent
    /// and the running CLI's package version can differ. Like flat_options,
    /// the resulting map may contain credentials and must never be logged.
    pub fn flat_options_with_runtime(
        &self,
        now_millis: i64,
        runtime: modpkg_config::Runtime<'_>,
        npm_root: &Path,
    ) -> io::Result<Map<String, Value>> {
        let cfg = self.config.config()?;
        let mut env = BTreeMap::new();
        for key in ["GITHUB_SERVER_URL", "RUNNER_ENVIRONMENT"] {
            if let Some(value) = self.config.env.get(key) {
                env.insert(key.to_owned(), value.clone());
            }
        }
        let mut flat = cfg.flat_with_runtime(now_millis, runtime, &mut env);
        if flat.get("cafile").is_some_and(Value::is_null) {
            flat.remove("cafile");
        }
        flat.insert("nodeVersion".into(), runtime.node_version.into());
        flat.insert("npmVersion".into(), self.version.into());
        flat.insert("nodeBin".into(), serde_json::json!(self.config.exec_path));
        let npm_bin = npm_root.join("bin/npm-cli.js");
        flat.insert("npmBin".into(), serde_json::json!(npm_bin));
        let tuf_cache = self.cache()?.join("_tuf");
        flat.insert("tufCache".into(), serde_json::json!(tuf_cache));
        if let Some(command) = &self.command {
            flat.insert("npmCommand".into(), command.as_str().into());
        }
        Ok(flat)
    }

    pub fn paths(&self) -> io::Result<Paths> {
        let global = self.config.get("global")? == Some("true")
            || self.config.get("location")? == Some("global");
        let cwd = &self.config.cwd;
        let prefix = if global {
            Path::new(self.config.get("prefix")?.unwrap_or_default())
        } else {
            cwd.as_path()
        };
        let windows = self.config.platform == "win32";
        Ok(Paths::new(cwd, prefix, global, windows))
    }

    pub fn exec<R>(
        &mut self,
        command: &str,
        args: Option<&[String]>,
        dispatch: impl FnOnce(&str, &[String]) -> R,
    ) -> io::Result<R> {
        self.config.config()?;
        self.command.get_or_insert_with(|| command.to_owned());
        Ok(dispatch(command, args.unwrap_or(&self.argv)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_error() {
        let mut npm = Npm::new(ConfigLoader::from_process().unwrap());
        let result = npm.load_with(|_| Err(io::Error::other("load error")), |_, _| {});
        assert_eq!(result.unwrap_err().to_string(), "load error");
        assert!(!npm.loaded());
        assert!(npm.config.config().is_err());
    }
}
