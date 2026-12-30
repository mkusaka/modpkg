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

struct DirectoryChange {
    path: std::path::PathBuf,
    version: Option<String>,
    repair: bool,
}

pub(super) struct Report {
    directories: std::collections::BTreeMap<String, DirectoryChange>,
    start: Instant,
    added: usize,
    changed: usize,
    removed: usize,
    json: bool,
    funded: Option<std::collections::HashSet<(String, Option<String>)>>,
    scripts: Vec<serde_json::Value>,
    pub details: Details,
}

impl Report {
    pub fn new(cfg: &Config) -> Self {
        let dry = cfg.get("dry-run") == Some("true");
        let long = cfg.get("long") == Some("true");
        let json = cfg.get("json") == Some("true");
        Self {
            directories: Default::default(),
            start: Instant::now(),
            added: 0,
            changed: 0,
            removed: 0,
            json,
            funded: (json && cfg.get("fund") != Some("false")).then(Default::default),
            scripts: Vec::new(),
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

    pub fn counts_funding(&self) -> bool {
        self.funded.is_some()
    }

    // Traverse the synthetic global root's dependencies like libnpmfund.
    // Actual inventories may also contain extraneous or cyclic subtrees.
    pub fn retained_funding(&mut self, tree: &modpkg_arborist::Tree) {
        let mut pending = vec![""];
        let mut seen = std::collections::HashSet::new();
        while let Some(location) = pending.pop() {
            let Some(node) = tree.inventory.get(location) else {
                continue;
            };
            if node.inert() || node.target.is_some() || !seen.insert(location) {
                continue;
            }
            if !location.is_empty() {
                self.funding(node.package_name(), node.version.as_deref(), &node.package);
            }
            pending.extend(
                node.edges_out
                    .values()
                    .filter_map(|edge| edge.to.as_deref()),
            );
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

    // Resolve and validate requests in user order. A preview can encounter
    // the same still-missing slot multiple times before the diff is printed.
    pub fn directory(
        &mut self,
        path: std::path::PathBuf,
        name: &str,
        version: Option<&str>,
        repair: bool,
    ) {
        self.directories
            .entry(name.into())
            .or_insert_with(|| DirectoryChange {
                path,
                version: version.map(str::to_owned),
                repair,
            });
    }

    pub fn flush_directories(&mut self) {
        use modpkg_arborist::add_rm_pkg_deps::compare_names;

        let pending = std::mem::take(&mut self.directories);
        let mut ordered: Vec<_> = pending.into_iter().collect();
        ordered.sort_by(|a, b| compare_names(&a.0, &b.0));
        for (name, entry) in ordered {
            let version = entry.version.as_deref();
            if entry.repair {
                self.repair(&entry.path, &name, version);
            } else {
                self.record(&entry.path, &name, None, version);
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

    // Arborist records logical locations, even when rebuilding under
    // a temporary prefix. Expose only the final native paths in JSON.
    pub fn scripts(&mut self, base: &Path, entries: Vec<serde_json::Value>) {
        for mut entry in entries {
            if let Some(location) = entry["path"].as_str() {
                let path = base.join(location);
                entry["path"] = serde_json::json!(native_path(&path));
            }
            self.scripts.push(entry);
        }
    }

    pub fn print(mut self, cfg: &Config) {
        if cfg.get("loglevel") == Some("silent") {
            return;
        }
        self.flush_directories();
        if self.json {
            let count = self.funded.map_or(0, |packages| packages.len() as u64);
            let mut result = self.details.report(count);
            if !self.scripts.is_empty() {
                result["unreviewedScripts"] = self.scripts.into();
            }
            println!("{result:#}");
        } else {
            for line in self.details.lines() {
                println!("{line}");
            }
            let elapsed = self.start.elapsed().as_millis();
            println!(
                "{}",
                summary(self.added, self.removed, self.changed, 0, elapsed)
            );
            if cfg.get("loglevel") != Some("error")
                && let Some(message) = crate::utils::reify_output::warning(&self.scripts, true)
            {
                eprintln!("mod warn install-scripts {message}");
            }
        }
    }
}
