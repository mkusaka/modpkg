//! Human-readable checks, in npm's action order.
use super::super::{ping, script_env::NPM_VERSION};
use modpkg_config::Config;
use modpkg_node_semver::{SemVer, satisfies};
use serde_json::Value;
use std::{env, path::Path, process::Command};

pub(super) type Check = Result<String, String>;

pub(super) struct Report {
    pub(super) silent: bool,
    color: bool,
    info: bool,
    failed: bool,
}

impl Report {
    pub(super) fn info(&self, text: &str) {
        if self.info && !self.silent {
            eprintln!("mod info doctor {text}");
        }
    }
    pub(super) fn warn(&self, text: &str) {
        if !self.silent {
            eprintln!("mod warn doctor {text}");
        }
    }
    pub(super) fn record(&mut self, title: &str, result: Check) {
        self.failed |= result.is_err();
        if self.silent {
            return;
        }
        println!("{title}");
        match result {
            Ok(message) => {
                println!(
                    "{}",
                    if self.color {
                        "\x1b[32mOk\x1b[39m"
                    } else {
                        "Ok"
                    }
                );
                if !message.is_empty() {
                    println!("{message}");
                }
            }
            Err(message) if self.color => {
                println!("\x1b[31mNot ok\x1b[39m\n\x1b[36m{message}\x1b[39m")
            }
            Err(message) => println!("Not ok\n{message}"),
        }
        println!();
    }
}

pub(super) fn run(cfg: &Config, groups: &[String], silent: bool) -> Result<(), String> {
    let mut report = Report {
        silent,
        color: matches!(cfg.get("color"), Some("true" | "always")),
        info: matches!(cfg.get("loglevel"), Some("info" | "verbose" | "silly")),
        failed: false,
    };
    report.info("Running checkup");
    let selected = |s: &str| groups.is_empty() || groups.iter().any(|g| g == s);
    let registry = cfg.get("registry").ok_or("Missing registry")?;
    if selected("registry") || selected("ping") || selected("connection") {
        report.info("Pinging registry");
        let result = if cfg.offline() {
            Err("offline".to_string())
        } else {
            ping::endpoint(registry, "-/ping").and_then(|url| {
                modpkg_npm_registry_fetch::get_with_config(url.as_str(), cfg)
                    .map(|_| String::new())
                    .map_err(|e| e.to_string())
            })
        };
        report.record("Connecting to the registry", result);
    }
    if selected("versions") {
        report.info("Getting npm package information");
        report.record("Checking npm version", npm(cfg));
        report.info("Getting Node.js release information");
        report.record("Checking node version", node(cfg));
    }
    if selected("registry") {
        let default = "https://registry.npmjs.org/";
        report.record(
            "Checking configured npm registry",
            if registry == default {
                Ok(format!("using default registry ({default})"))
            } else {
                Err(format!("Try `npm config set registry={default}`"))
            },
        );
    }
    let prefix = Path::new(cfg.get("prefix").unwrap_or("/usr/local"));
    if selected("environment") {
        report.info("Finding git in your PATH");
        let path = env::var_os("PATH").unwrap_or_default();
        let git = env::split_paths(&path)
            .map(|dir| dir.join(if cfg!(windows) { "git.exe" } else { "git" }))
            .find(|path| {
                #[cfg(unix)]
                if rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_err() {
                    return false;
                }
                path.is_file()
            });
        if git.is_none() {
            report.warn("getGitPath git not found");
        }
        report.record(
            "Checking for git executable in PATH",
            git.map(|p| p.display().to_string())
                .ok_or_else(|| "Error: Install git and ensure it's in your PATH.".into()),
        );
        report.info("getBinPath Finding npm global bin in your PATH");
        let bin = if cfg!(windows) {
            prefix.to_owned()
        } else {
            prefix.join("bin")
        };
        report.record(
            "Checking for global bin folder in PATH",
            if env::split_paths(&path).any(|p| p == bin) {
                Ok(bin.display().to_string())
            } else {
                Err(format!("Error: Add {} to your $PATH", bin.display()))
            },
        );
    }
    #[cfg(unix)]
    if selected("permissions") || selected("cache") {
        super::permissions::run(
            &mut report,
            cfg,
            prefix,
            selected("permissions"),
            selected("cache"),
        )?;
    }
    if !report.failed {
        Ok(())
    } else if silent {
        Err("Some problems found. Check logs or disable silent mode for recommendations.".into())
    } else {
        Err("Some problems found. See above for recommendations.".into())
    }
}

fn npm(cfg: &Config) -> Check {
    if cfg.offline() {
        return Err("offline".into());
    }
    let url = ping::endpoint(cfg.registry_for("npm"), "npm")?;
    let bytes =
        modpkg_npm_registry_fetch::get_with_config(url.as_str(), cfg).map_err(|e| e.to_string())?;
    let data: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let latest = data["dist-tags"]["latest"]
        .as_str()
        .and_then(|s| SemVer::parse(s).ok())
        .ok_or("Missing npm latest version")?;
    if SemVer::parse(NPM_VERSION).unwrap() >= latest {
        Ok(format!("current: v{NPM_VERSION}, latest: v{latest}"))
    } else {
        Err(format!("Use npm v{latest}"))
    }
}
fn node(cfg: &Config) -> Check {
    if cfg.offline() {
        return Err("offline".into());
    }
    let version = Command::new("node")
        .arg("--version")
        .output()
        .map_err(|_| "Cannot run node --version")?;
    if !version.status.success() {
        return Err("Cannot run node --version".into());
    }
    let bytes = modpkg_npm_registry_fetch::get_remote("https://nodejs.org/dist/index.json", cfg)
        .map_err(|e| e.to_string())?;
    let data: Vec<Value> = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    recommendation(String::from_utf8_lossy(&version.stdout).trim(), &data)
}
fn recommendation(current: &str, data: &[Value]) -> Check {
    let range = format!("^{current}");
    let recommended = data
        .iter()
        .filter_map(|row| {
            let version = row["version"].as_str()?;
            if row["lts"] == true
                || row["lts"].as_str().is_some_and(|s| !s.is_empty())
                || satisfies(version, &range)
            {
                SemVer::parse(version).ok()
            } else {
                None
            }
        })
        .max()
        .ok_or("No recommended node release")?;
    if SemVer::parse(current).map_err(|_| "Invalid node version")? >= recommended {
        Ok(format!("current: {current}, recommended: v{recommended}"))
    } else {
        Err(format!("Use node v{recommended} (current: {current})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn node_out_of_date() {
        let data = serde_json::json!([{"version":"v3.0.0","lts":false},{"version":"v2.1.0","lts":false},{"version":"v1.0.0","lts":"Release"}]);
        let data = data.as_array().unwrap();
        assert_eq!(
            recommendation("v0.0.1", data),
            Err("Use node v1.0.0 (current: v0.0.1)".into())
        );
        assert_eq!(
            recommendation("v2.0.0", data),
            Err("Use node v2.1.0 (current: v2.0.0)".into())
        );
        assert_eq!(
            recommendation("v2.1.0", data),
            Ok("current: v2.1.0, recommended: v2.1.0".into())
        );
    }
}
