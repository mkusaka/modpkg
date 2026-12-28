//! Temporary registry-scoped overrides from npm/cli lib/utils/oidc.js.
//! The caller supplies identity and exchange transports. No token is saved.
use crate::{Config, Source};
use serde_json::{Map, Value};
use std::{cell::RefCell, rc::Rc};

pub type Options = Rc<RefCell<Map<String, Value>>>;
pub type SharedConfig = Rc<RefCell<Config>>;

struct Active {
    config: SharedConfig,
    opts: Options,
    key: String,
    token: String,
    previous_cli: Option<Vec<String>>,
    previous_option: Option<Value>,
}

#[derive(Default)]
pub struct Exchange(Option<Active>);

#[derive(Clone, Copy)]
pub enum Provider {
    Unsupported,
    Gitlab,
    Circle,
    Github { request_permitted: bool },
}

impl Exchange {
    fn clear(&mut self, config: &SharedConfig, opts: &Options) {
        let Some(active) = self.0.take() else {
            return;
        };
        let key = &active.key;
        {
            let mut previous = active.config.borrow_mut();
            let cli = previous.layers.entry(Source::Cli).or_default();
            if cli.get(key).and_then(|v| v.last()) == Some(&active.token) {
                if let Some(old) = active.previous_cli {
                    cli.insert(key.clone(), old);
                } else {
                    cli.remove(key);
                }
            }
        }
        let restore = |options: &Options, old: Option<Value>| {
            let mut map = options.borrow_mut();
            if map.get(key).and_then(Value::as_str) == Some(active.token.as_str()) {
                if let Some(value) = old {
                    map.insert(key.clone(), value);
                } else {
                    map.remove(key);
                }
            }
        };
        restore(&active.opts, active.previous_option);
        if !Rc::ptr_eq(opts, &active.opts) {
            restore(opts, config.borrow().get(key).map(Value::from));
        }
    }

    /// Clear the previous exchange even when provider detection or transport fails.
    pub fn run(
        &mut self,
        config: &SharedConfig,
        opts: &Options,
        registry: &str,
        identity: Identity<'_>,
        request: impl FnOnce(&str) -> Option<String>,
        exchange: impl FnOnce(&str) -> Result<Option<String>, std::io::Error>,
    ) -> bool {
        self.clear(config, opts);
        let Ok(registry) = url::Url::parse(registry) else {
            return false;
        };
        if !matches!(registry.scheme(), "https" | "http")
            || registry.host_str().is_none()
            || !registry.username().is_empty()
            || registry.password().is_some()
        {
            return false;
        }
        let scope = &registry[url::Position::BeforeHost..url::Position::AfterPath];
        let id = match (identity.provider, identity.token.filter(|s| !s.is_empty())) {
            (Provider::Unsupported, _) => None,
            (_, Some(token)) => Some(token.to_owned()),
            (
                Provider::Github {
                    request_permitted: true,
                },
                None,
            ) => request(&format!("npm:{}", registry.host_str().unwrap())),
            _ => None,
        };
        let Some(id) = id.filter(|s| !s.is_empty()) else {
            return false;
        };
        let Ok(Some(token)) = exchange(&id) else {
            return false;
        };
        if token.is_empty() {
            return false;
        }
        let key = format!("//{scope}:_authToken");
        let previous_cli = config
            .borrow_mut()
            .layers
            .entry(Source::Cli)
            .or_default()
            .insert(key.clone(), vec![token.clone()]);
        let previous_option = opts
            .borrow_mut()
            .insert(key.clone(), Value::String(token.clone()));
        self.0 = Some(Active {
            config: config.clone(),
            opts: opts.clone(),
            key,
            token,
            previous_cli,
            previous_option,
        });
        true
    }
}

pub struct Identity<'a> {
    pub provider: Provider,
    pub token: Option<&'a str>,
}

impl Drop for Exchange {
    fn drop(&mut self) {
        if let Some(active) = &self.0 {
            self.clear(&active.config.clone(), &active.opts.clone());
        }
    }
}

pub mod ci;
pub mod publish;

#[cfg(test)]
mod tests;
