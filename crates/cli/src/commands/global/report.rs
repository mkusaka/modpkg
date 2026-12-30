//! Translate planned global changes into the same reify output as local installs.
use crate::utils::reify_output::{
    diff::{Details, Package},
    summary,
};
use modpkg_config::Config;
use std::{borrow::Cow, io::IsTerminal, path::Path, time::Instant};

// Arborist inventory keys use forward slashes even on Windows. Convert
// only the public report, keeping the lexical paths used for filesystem
// checks and rollback untouched.
pub(super) fn native_path(path: &Path) -> Cow<'_, Path> {
    #[cfg(windows)]
    if let Some(text) = path.to_str()
        && text.contains('/')
    {
        return Cow::Owned(text.replace('/', "\\").into());
    }
    Cow::Borrowed(path)
}

#[cfg(test)]
#[test]
fn nested_scoped_locations_use_native_separators() {
    let mixed = Path::new("root").join("node_modules/@scope/tool/node_modules/leaf");
    let expected: std::path::PathBuf = [
        "root",
        "node_modules",
        "@scope",
        "tool",
        "node_modules",
        "leaf",
    ]
    .into_iter()
    .collect();
    assert_eq!(native_path(&mixed).as_os_str(), expected.as_os_str());
}

pub(super) struct Report {
    start: Instant,
    added: usize,
    changed: usize,
    removed: usize,
    json: bool,
    funded: Option<std::collections::HashSet<(String, Option<String>)>>,
    pub details: Details,
}

impl Report {
    pub fn new(cfg: &Config) -> Self {
        let dry = cfg.get("dry-run") == Some("true");
        let long = cfg.get("long") == Some("true");
        let json = cfg.get("json") == Some("true");
        Self {
            start: Instant::now(),
            added: 0,
            changed: 0,
            removed: 0,
            json,
            funded: (json && cfg.get("fund") != Some("false")).then(Default::default),
            details: Details::new(dry, long, json)
                .with_color(cfg.color_for_tty(std::io::stdout().is_terminal())),
        }
    }

    // Global installs suppress the human funding hint, but not the JSON
    // count. Deduplicate across staged requests as libnpmfund does.
    pub fn funding(&mut self, name: &str, version: Option<&str>, package: &serde_json::Value) {
        if let Some(funded) = &mut self.funded
            && modpkg_libnpmfund::is_valid_funding(&package["funding"])
        {
            funded.insert((name.to_owned(), version.map(str::to_owned)));
        }
    }

    pub fn tree_funding(&mut self, tree: &modpkg_arborist::Tree) {
        if self.funded.is_none() {
            return;
        }
        for (location, node) in tree.inventory.iter() {
            if !location.is_empty() && node.target.is_none() && !node.inert() {
                self.funding(node.package_name(), node.version.as_deref(), &node.package);
            }
        }
    }

    pub fn record(&mut self, path: &Path, name: &str, old: Option<&str>, version: Option<&str>) {
        if old.is_some() {
            self.change(path, name, old, version);
        } else {
            let native = native_path(path);
            self.details.add(
                Package {
                    path: native.as_ref(),
                    name,
                    version,
                },
                true,
            );
            self.added += 1;
        }
    }

    pub fn repair(&mut self, path: &Path, name: &str, version: Option<&str>) {
        self.change(path, name, version, version);
    }

    pub fn change(&mut self, path: &Path, name: &str, old: Option<&str>, version: Option<&str>) {
        let native = native_path(path);
        let package = Package {
            path: native.as_ref(),
            name,
            version,
        };
        self.details.change(
            Package {
                version: old,
                ..package
            },
            package,
        );
        self.changed += 1;
    }

    pub fn removal(&mut self, count: usize) {
        self.removed += count;
    }

    pub fn print(self, cfg: &Config) {
        if cfg.get("loglevel") == Some("silent") {
            return;
        }
        if self.json {
            let count = self.funded.map_or(0, |packages| packages.len() as u64);
            println!(
                "{}",
                serde_json::to_string_pretty(&self.details.report(count)).unwrap()
            );
        } else {
            for line in self.details.lines() {
                println!("{line}");
            }
            let elapsed = self.start.elapsed().as_millis();
            println!(
                "{}",
                summary(self.added, self.removed, self.changed, 0, elapsed)
            );
        }
    }
}
