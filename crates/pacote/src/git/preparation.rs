//! Scoped equivalent of pacote's _PACOTE_NO_PREPARE_ for synchronous
//! native preparation callbacks. Never mutate process-wide environment.
use crate::fetcher::{InstallConfig, InstallOptions};
use modpkg_config::Config;
use std::{cell::RefCell, io};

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

struct Active;
impl Drop for Active {
    fn drop(&mut self) {
        let _ = ACTIVE.with_borrow_mut(Vec::pop);
    }
}

pub(super) fn run(pin: &str, callback: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    if ACTIVE.with_borrow(|stack| stack.iter().any(|item| item == pin)) {
        return Ok(());
    }
    ACTIVE.with_borrow_mut(|stack| stack.push(pin.to_owned()));
    let _active = Active;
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
