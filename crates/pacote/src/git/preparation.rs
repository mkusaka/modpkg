//! Scoped equivalent of pacote's _PACOTE_NO_PREPARE_ for synchronous
//! native preparation callbacks. Never mutate process-wide environment.
use crate::fetcher::{InstallConfig, InstallOptions};
use modpkg_config::Config;
use std::{cell::RefCell, io, path::Path, process::Command};

thread_local! {
    static ACTIVE: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub struct PreparationContext {
    pub no_prepare: Vec<String>,
    pub install: InstallConfig,
}

/// Inspect the current chain from an authorized preparer. The command
/// metadata describes a local install and is never executed by pacote.
pub fn preparation_context(config: &Config) -> Option<PreparationContext> {
    let no_prepare = ACTIVE.with_borrow(Clone::clone);
    if no_prepare.is_empty() {
        return None;
    }
    let options = InstallOptions {
        offline: config.offline(),
        prefer_offline: config.prefer_offline(),
        prefer_online: config.get("prefer-online") == Some("true"),
        before: config.get("before"),
        ..Default::default()
    };
    Some(PreparationContext {
        no_prepare,
        install: InstallConfig::new(&config.cache(), options),
    })
}

impl PreparationContext {
    /// Configure a caller-selected installer without starting a process.
    /// Only the child receives the preparation chain. A parent performing
    /// a global installation must still prepare each checkout locally.
    pub fn configure_install(&self, command: &mut Command, checkout: &Path) {
        command
            .current_dir(checkout)
            .env("_PACOTE_NO_PREPARE_", self.no_prepare.join("\n"))
            .env_remove("NPM_CONFIG_GLOBAL")
            .env("npm_config_global", "false")
            .args(&self.install.npm_install_cmd)
            .args(&self.install.npm_cli_config);
    }

    /// Propagate a snapshot into a worker preparing a nested Git dependency.
    /// Preserve any active ancestor on the worker, and restore its prior
    /// scope even if preparation fails or unwinds.
    pub fn scope<T>(&self, task: impl FnOnce() -> T) -> T {
        let _restore = ACTIVE.with_borrow_mut(|stack| {
            let previous = stack.len();
            for pin in &self.no_prepare {
                if !stack.contains(pin) {
                    stack.push(pin.clone());
                }
            }
            Active(previous)
        });
        task()
    }
}

struct Active(usize);
impl Drop for Active {
    fn drop(&mut self) {
        ACTIVE.with_borrow_mut(|stack| stack.truncate(self.0));
    }
}

pub(super) fn run(pin: &str, callback: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    if ACTIVE.with_borrow(|stack| stack.iter().any(|item| item == pin)) {
        return Ok(());
    }
    let _active = ACTIVE.with_borrow_mut(|stack| {
        let previous = stack.len();
        stack.push(pin.to_owned());
        Active(previous)
    });
    callback()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_callback_does_not_suppress_retry() {
        let cfg = Config::default();
        let pin = "local-a";
        let result = run(pin, || Err(io::Error::other("failed")));
        assert!(result.is_err());
        assert!(preparation_context(&cfg).is_none());
        let mut retried = false;
        run(pin, || {
            retried = true;
            assert_eq!(preparation_context(&cfg).unwrap().no_prepare, [pin]);
            Ok(())
        })
        .unwrap();
        assert!(retried);
    }
}
