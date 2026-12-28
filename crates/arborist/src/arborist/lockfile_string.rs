//! Arborist constructor options and non-mutating lockfile serialization.
use crate::{Arborist, Edge, Error, InstallStrategy, Shrinkwrap, Tree};
use serde_json::Value;
use std::{fs, path::Path};

impl Arborist {
    pub fn from_options(path: impl AsRef<Path>, options: &Value) -> Result<Self, Error> {
        match &options["saveType"] {
            Value::Null | Value::Bool(false) => {}
            Value::Number(n) if n.as_f64() == Some(0.0) => {}
            Value::String(s) if s.is_empty() => {}
            Value::String(s) => {
                s.parse::<crate::add_rm_pkg_deps::SaveType>()?;
            }
            other => return Err(Error::new("EUSAGE", format!("Invalid saveType {other}"))),
        }
        let mut arb = if options["global"] == true {
            if options["workspaces"]
                .as_array()
                .is_some_and(|names| !names.is_empty())
            {
                return Err(Error::new(
                    "EUSAGE",
                    "Cannot operate on workspaces in global mode",
                ));
            }
            Self::new_global(path, &[])?
        } else {
            let strategy = options["installStrategy"]
                .as_str()
                .unwrap_or("hoisted")
                .parse()?;
            Self::new(path).with_install_strategy(strategy)
        };
        if let Some(raw) = options["registry"].as_str().filter(|s| !s.is_empty()) {
            let invalid = || Error::new("EINVALIDREGISTRY", "Invalid registry URL");
            let normalized = format!("{}/", raw.trim_end_matches('/'));
            let url = url::Url::parse(&normalized).map_err(|_| invalid())?;
            if !matches!(url.scheme(), "http" | "https")
                || url.host().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err(invalid());
            }
            arb.registry = Some(url);
        }
        let version = &options["lockfileVersion"];
        if !version.is_null() {
            let Some(number @ 1..=3) = version.as_u64() else {
                let value = version
                    .as_str()
                    .map_or_else(|| version.to_string(), str::to_owned);
                return Err(Error::new(
                    "ELOCKFILEVERSION",
                    format!("Invalid lockfileVersion config: {value}"),
                ));
            };
            arb.lockfile_version = Some(number);
        }
        arb.replace_registry_host = options["replaceRegistryHost"]
            .as_str()
            .filter(|host| !matches!(*host, "" | "npmjs"))
            .map(str::to_owned);
        Ok(arb)
    }

    /// Base URL for callers supplying registry metadata. The constructor
    /// normalizes a trailing slash independently of replaceRegistryHost.
    pub fn registry(&self) -> &str {
        self.registry
            .as_ref()
            .map_or("https://registry.npmjs.org/", url::Url::as_str)
    }

    pub fn lockfile_version(&self) -> Option<u64> {
        self.lockfile_version
    }

    pub fn replace_registry_host(&self) -> &str {
        self.replace_registry_host
            .as_deref()
            .unwrap_or("registry.npmjs.org")
    }

    pub fn install_strategy(&self) -> InstallStrategy {
        if self.linked {
            InstallStrategy::Linked
        } else {
            self.install_strategy
        }
    }

    /// Reuse a caller-owned ideal tree or build it from the project once.
    /// No lockfile, manifest or installation is written by this method.
    pub fn lockfile_string(
        &self,
        ideal: Option<&Tree>,
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
    ) -> Result<String, Error> {
        let built;
        let tree = match ideal {
            Some(tree) => tree,
            None => {
                let bytes = fs::read(self.path.join("package.json"))
                    .map_err(|e| Error::new("EIO", e.to_string()))?;
                let pkg = serde_json::from_slice(&bytes)
                    .map_err(|e| Error::new("EJSONPARSE", e.to_string()))?;
                let lock = match self.load_virtual() {
                    Ok(tree) => Some(tree),
                    Err(e) if e.code == "ENOLOCK" => None,
                    Err(e) => return Err(e),
                };
                built = self.build_ideal_tree_at(pkg, lock.as_ref(), &[], fetch)?;
                &built
            }
        };
        let lock = tree.lockfile_for_strategy(self.lockfile_version, false, self.linked)?;
        Shrinkwrap::render(&lock, &[])
    }
}
