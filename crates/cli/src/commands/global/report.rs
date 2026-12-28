//! Translate planned global changes into the same reify output as local installs.
use crate::utils::reify_output::{
    diff::{Details, Package},
    summary,
};
use modpkg_config::Config;
use std::{path::Path, time::Instant};

pub(super) struct Report {
    start: Instant,
    added: usize,
    changed: usize,
    removed: usize,
    json: bool,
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
            details: Details::new(dry, long, json),
        }
    }

    pub fn record(&mut self, path: &Path, name: &str, old: Option<&str>, version: Option<&str>) {
        let ideal = Package {
            path,
            name,
            version,
        };
        if let Some(previous) = old {
            let actual = Package {
                version: Some(previous),
                ..ideal
            };
            self.details.change(actual, ideal);
            self.changed += 1;
        } else {
            self.details.add(ideal, true);
            self.added += 1;
        }
    }

    pub fn repair(&mut self, path: &Path, name: &str, version: Option<&str>) {
        let package = Package {
            path,
            name,
            version,
        };
        self.details.change(package, package);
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
            println!(
                "{}",
                serde_json::to_string_pretty(&self.details.report(0)).unwrap()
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
