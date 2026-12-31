//! Native port of @npmcli/run-script (ISC, see LICENSE).
mod make_spawn_args;
mod package_envs;
mod run_script_pkg;
mod set_path;
#[cfg(unix)]
mod signal_manager;
mod validate_options;

pub use validate_options::{TypeError, validate_options};

#[cfg(windows)]
pub use make_spawn_args::node_bin;
pub use make_spawn_args::{default_shell, make_spawn_args};
pub use package_envs::{array_index, package_envs};
pub use run_script_pkg::{
    command_banner, package_script, run_foreground_pkg, run_script_pkg, script_banner,
    script_command,
};

use modpkg_package_json::PackageJson;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

#[derive(Debug, Default)]
pub struct RunOptions {
    pub path: PathBuf,
    pub event: String,
    pub args: Vec<String>,
    pub cmd: Option<String>,
    pub script_shell: Option<PathBuf>,
    pub env: BTreeMap<String, String>,
    pub bin_paths: Vec<PathBuf>,
    pub node_gyp: Option<PathBuf>,
    pub inherit: bool,
}

impl RunOptions {
    pub fn new(path: &Path, event: &str) -> Self {
        Self {
            path: path.into(),
            event: event.into(),
            ..Self::default()
        }
    }

    fn node_gyp_override(&self) -> Option<&Path> {
        self.node_gyp
            .as_deref()
            .filter(|p| !p.as_os_str().is_empty())
    }

    fn explicit_node_gyp(&self) -> Option<PathBuf> {
        if let Some(path) = self.node_gyp_override() {
            return Some(path.to_owned());
        }
        let configured = self
            .env
            .get("npm_config_node_gyp")
            .map(std::ffi::OsString::from)
            .or_else(|| std::env::var_os("npm_config_node_gyp"));
        configured.filter(|p| !p.is_empty()).map(PathBuf::from)
    }

    fn configured_node_gyp(&self) -> Option<PathBuf> {
        if let Some(path) = self.explicit_node_gyp() {
            return Some(path);
        }
        let search = self
            .env
            .get("PATH")
            .map(std::ffi::OsString::from)
            .or_else(|| std::env::var_os("PATH"))?;
        modpkg_config::node_gyp(&search)
    }

    fn validate(&self) -> io::Result<()> {
        if self.event.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "valid event not provided to runScript",
            ));
        }
        if self.path.as_os_str().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "valid path not provided to runScript",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct ScriptResult {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub signal: Option<i32>,
}

pub fn run_script(opts: &RunOptions) -> io::Result<ScriptResult> {
    opts.validate()?;
    // @npmcli/run-script lib/run-script.js normalizes only the local
    // package. run_script_pkg receives its caller's manifest as supplied.
    let mut pkg = PackageJson::load_for_normalize(&opts.path).map_err(|error| {
        let kind = if error.starts_with("ENOENT:") {
            io::ErrorKind::NotFound
        } else if error.starts_with("EJSONPARSE:") {
            io::ErrorKind::InvalidData
        } else {
            io::ErrorKind::Other
        };
        io::Error::new(kind, error)
    })?;
    pkg.normalize().map_err(io::Error::other)?;
    run_script_pkg(opts, &pkg.content)
}

// npm/run-script v11.0.0 test/run-script.js "no package provided,
// local package read" and "package provided, skip look up".
#[test]
fn local_manifest_normalization_does_not_affect_supplied_packages() {
    let tmp = tempfile::tempdir().unwrap();
    let opts = RunOptions::new(tmp.path(), "test");
    let file = tmp.path().join("package.json");
    for input in ["null", "false", "0", r#""""#] {
        std::fs::write(&file, input).unwrap();
        let err = run_script(&opts).unwrap_err();
        assert_eq!(err.to_string(), modpkg_package_json::NO_CONTENT);
        let supplied = run_script_pkg(&opts, &serde_json::json!({})).unwrap();
        assert_eq!(supplied.code, 0);
    }
    std::fs::write(file, "{").unwrap();
    let error = run_script(&opts).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().starts_with("EJSONPARSE:"));
}
