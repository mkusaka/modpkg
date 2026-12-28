//! Optional staged loading for callers that need npm's pre-load checks.
use crate::{Config, Env, Environment, Source};
use std::{
    env, io,
    path::{Path, PathBuf},
};

pub(super) type Reader<'a> = dyn FnMut(Source, &Path) -> io::Result<String> + 'a;

pub(super) fn process_env() -> (Env, Vec<String>) {
    let mut order = Vec::new();
    let raw = env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .inspect(|(key, _)| {
            if super::is_config_name(key) {
                order.push(key.clone());
            }
        })
        .collect();
    (raw, order)
}

pub struct ReadDiagnostic {
    pub level: &'static str,
    pub category: &'static str,
    pub message: String,
    pub error: io::Error,
}

/// Captures the invocation before loading any files. Only individual CLI
/// overrides may be changed. Callers cannot replace or remove whole layers.
///
/// ```compile_fail
/// use modpkg_config::{ConfigLoader, Source};
/// let mut loader = ConfigLoader::from_process().unwrap();
/// loader.config.layers.insert(Source::User, Default::default());
/// ```
///
/// ```compile_fail
/// use modpkg_config::{ConfigLoader, Source};
/// let mut loader = ConfigLoader::from_process().unwrap();
/// loader.config.layers.remove(&Source::User);
/// ```
pub struct ConfigLoader {
    pub cwd: PathBuf,
    pub env: Env,
    env_order: Vec<String>,
    pub exec_path: PathBuf,
    pub platform: &'static str,
    config: Config,
    inspection: bool,
}

impl ConfigLoader {
    pub fn from_process() -> io::Result<Self> {
        let (env, env_order) = process_env();
        Ok(Self {
            cwd: env::current_dir()?,
            env,
            env_order,
            exec_path: env::current_exe()?,
            platform: match env::consts::OS {
                "windows" => "win32",
                "macos" => "darwin",
                other => other,
            },
            config: Config::default(),
            inspection: false,
        })
    }

    fn environment(&self) -> Environment<'_> {
        Environment {
            raw: &self.env,
            order: &self.env_order,
        }
    }

    pub fn loaded(&self) -> bool {
        self.config.layers.contains_key(&Source::Default)
    }

    /// The effective global prefix is not known until npmrc and environment
    /// precedence have been applied.
    pub fn global_prefix(&self) -> Option<&Path> {
        self.config.get("prefix").map(Path::new)
    }

    fn before_load(&self) -> io::Result<()> {
        if self.loaded() {
            let message = "attempting to load npm config multiple times";
            return Err(io::Error::other(message));
        }
        Ok(())
    }

    pub fn load(&mut self, cli: &Env, builtin: Option<&Path>) -> io::Result<()> {
        self.before_load()?;
        self.config = Config::load_inner(&self.cwd, self.environment(), cli, builtin, None)?;
        Ok(())
    }

    /// Inspect available values despite read errors. The resulting snapshot
    /// cannot be saved or supplied to an install. Normal loading stays strict.
    pub fn inspect(
        &mut self,
        cli: &Env,
        builtin: Option<&Path>,
        mut read: impl FnMut(&Path) -> io::Result<String>,
    ) -> io::Result<Vec<ReadDiagnostic>> {
        self.before_load()?;
        let mut logs = Vec::new();
        let mut reader = |source: Source, path: &Path| match read(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                let name = format!("{source:?}").to_ascii_lowercase();
                logs.push(ReadDiagnostic {
                    level: "verbose",
                    category: "config",
                    message: format!("error loading {name} config"),
                    error,
                });
                Err(io::ErrorKind::NotFound.into())
            }
            result => result,
        };
        self.config = Config::load_with_reader(
            &self.cwd,
            self.environment(),
            cli,
            builtin,
            None,
            &mut reader,
        )?;
        self.inspection = true;
        Ok(logs)
    }

    pub fn get(&self, key: &str) -> io::Result<Option<&str>> {
        self.find(key)?;
        Ok(self.config.get(key))
    }

    pub fn find(&self, key: &str) -> io::Result<Option<Source>> {
        self.config.find(key)
    }

    fn writable(&self, action: &str) -> io::Result<()> {
        if !self.loaded() {
            return Err(io::Error::other(format!(
                "call config.load() before {action}"
            )));
        }
        if self.inspection {
            return Err(io::Error::other("configuration inspection is read-only"));
        }
        Ok(())
    }

    /// Access the validated configuration after normal loading. An inspection
    /// may have skipped unreadable files and cannot be used for commands.
    pub fn config(&self) -> io::Result<&Config> {
        self.writable("using the configuration")?;
        Ok(&self.config)
    }

    pub fn set(&mut self, key: &str, value: &str) -> io::Result<()> {
        self.writable("setting values")?;
        let mut cli = self.config.layers[&Source::Cli].clone();
        cli.insert(key.to_owned(), vec![value.to_owned()]);
        self.config.insert_layer(Source::Cli, cli)
    }

    pub fn delete(&mut self, key: &str) -> io::Result<()> {
        self.writable("deleting values")?;
        let cli = self.config.layers.entry(Source::Cli).or_default();
        cli.remove(key);
        Ok(())
    }

    pub fn save(&self, source: Source, changes: &Env) -> io::Result<()> {
        self.writable("saving")?;
        self.config.save(source, changes)
    }
}
