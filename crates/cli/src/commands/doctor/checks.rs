//! Human-readable checks, in npm's action order.
use super::super::{ping, script_env::NPM_VERSION};
use modpkg_config::Config;
use modpkg_node_semver::{SemVer, satisfies};
use serde_json::Value;
use std::{env, io::IsTerminal, path::Path, process::Command};

pub(super) type Check = Result<String, String>;

pub(super) struct Report<'a> {
    emit: &'a dyn Fn(bool, &str),
    pub(super) silent: bool,
    color: bool,
    info: bool,
    failed: bool,
}

impl Report<'_> {
    pub(super) fn info(&self, text: &str) {
        if self.info && !self.silent {
            (self.emit)(true, &format!("mod info doctor {text}"));
        }
    }
    pub(super) fn warn(&self, text: &str) {
        if !self.silent {
            (self.emit)(true, &format!("mod warn doctor {text}"));
        }
    }
    pub(super) fn record(&mut self, title: &str, result: Check) {
        self.failed |= result.is_err();
        if self.silent {
            return;
        }
        let body = match result {
            Ok(message) => {
                let label = if self.color {
                    "\x1b[32mOk\x1b[39m"
                } else {
                    "Ok"
                };
                if message.is_empty() {
                    label.to_string()
                } else {
                    format!("{label}\n{message}")
                }
            }
            Err(message) if self.color => {
                format!("\x1b[31mNot ok\x1b[39m\n\x1b[36m{message}\x1b[39m")
            }
            Err(message) => format!("Not ok\n{message}"),
        };
        (self.emit)(false, &format!("{title}\n{body}\n"));
    }
    #[cfg(unix)]
    pub(super) fn error(&self, text: &str) {
        if !self.silent {
            (self.emit)(true, &format!("mod error doctor {text}"));
        }
    }
}

// Separate probes from reporting so comprehensive checkups can run against
// isolated directories and recorded release feeds without touching the network.
struct PingFailure {
    code: Option<String>,
    message: String,
}
impl PingFailure {
    fn describe(self) -> String {
        if let Some(code) = self
            .code
            .as_deref()
            .and_then(|s| s.strip_prefix('E'))
            .filter(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()))
        {
            format!("{code} {}", self.message)
        } else {
            self.message
        }
    }
}
trait Probes {
    fn ping(&self, cfg: &Config, registry: &str) -> Result<(), PingFailure>;
    fn npm(&self, cfg: &Config) -> Check;
    fn node(&self, cfg: &Config) -> Check;
    fn path(&self) -> std::ffi::OsString;
    #[cfg(unix)]
    fn permissions(
        &self,
        report: &mut Report,
        cfg: &Config,
        prefix: &Path,
        permissions: bool,
        cache: bool,
    ) -> Result<(), String>;
}
struct System;
impl Probes for System {
    fn ping(&self, cfg: &Config, registry: &str) -> Result<(), PingFailure> {
        let url = ping::endpoint(registry, "-/ping").map_err(|message| PingFailure {
            code: None,
            message,
        })?;
        modpkg_npm_registry_fetch::get_with_config(url.as_str(), cfg)
            .map(drop)
            .map_err(|e| {
                let status = e.get_ref().and_then(|source| {
                    source.downcast_ref::<modpkg_npm_registry_fetch::errors::HttpError>()
                });
                if let Some(status) = status
                    && url.as_str() == "https://registry.npmjs.org/-/ping"
                {
                    // Never print registry-provided response text or custom URLs.
                    PingFailure {
                        code: Some(status.code.clone()),
                        message: format!("{} - GET {url}", status.status),
                    }
                } else {
                    PingFailure {
                        code: None,
                        message: e.to_string(),
                    }
                }
            })
    }
    fn npm(&self, cfg: &Config) -> Check {
        npm(cfg)
    }
    fn node(&self, cfg: &Config) -> Check {
        node(cfg)
    }
    fn path(&self) -> std::ffi::OsString {
        env::var_os("PATH").unwrap_or_default()
    }
    #[cfg(unix)]
    fn permissions(
        &self,
        report: &mut Report,
        cfg: &Config,
        prefix: &Path,
        permissions: bool,
        cache: bool,
    ) -> Result<(), String> {
        super::permissions::run(
            report,
            cfg,
            prefix,
            permissions,
            cache,
            &super::permissions::Local,
        )
    }
}

fn proxy_error(cfg: &Config) -> Option<String> {
    let proxy = cfg.get("https-proxy").or_else(|| cfg.get("proxy"))?;
    let proxy = url::Url::parse(proxy).ok()?;
    if matches!(
        proxy.scheme(),
        "http" | "https" | "socks" | "socks4" | "socks4a" | "socks5" | "socks5h"
    ) {
        return None;
    }
    // Do not include credentials or query parameters in diagnostics.
    Some(format!(
        "Invalid protocol `{}:` connecting to proxy `{}`",
        proxy.scheme(),
        proxy.host_str()?
    ))
}

pub(super) fn run(cfg: &Config, groups: &[String], silent: bool) -> Result<(), String> {
    checkup(cfg, groups, silent, &System, &|error, text| {
        if error {
            eprintln!("{text}")
        } else {
            println!("{text}")
        }
    })
}
fn checkup(
    cfg: &Config,
    groups: &[String],
    silent: bool,
    probes: &dyn Probes,
    emit: &dyn Fn(bool, &str),
) -> Result<(), String> {
    let mut report = Report {
        emit,
        silent,
        color: cfg.color_for_tty(std::io::stdout().is_terminal()),
        info: matches!(cfg.get("loglevel"), Some("info" | "verbose" | "silly")),
        failed: false,
    };
    report.info("Running checkup");
    let selected = |s: &str| groups.is_empty() || groups.iter().any(|g| g == s);
    let registry = cfg.get("registry").ok_or("Missing registry")?;
    let blocked = if cfg.offline() {
        Some("offline".into())
    } else {
        proxy_error(cfg)
    };
    if selected("registry") || selected("ping") || selected("connection") {
        report.info("Pinging registry");
        let result = blocked.as_ref().map_or_else(
            || {
                probes
                    .ping(cfg, registry)
                    .map(|()| String::new())
                    .map_err(PingFailure::describe)
            },
            |e| Err(e.clone()),
        );
        report.record("Connecting to the registry", result);
    }
    if selected("versions") {
        report.info("Getting npm package information");
        let version_check = |f: &dyn Fn() -> Check| {
            blocked.as_ref().map_or_else(f, |e| {
                Err(if cfg.offline() {
                    e.clone()
                } else {
                    format!("Error: {e}")
                })
            })
        };
        report.record("Checking npm version", version_check(&|| probes.npm(cfg)));
        report.info("Getting Node.js release information");
        report.record("Checking node version", version_check(&|| probes.node(cfg)));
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
        let path = probes.path();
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
        probes.permissions(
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
    let url = ping::endpoint(cfg.registry_for("npm"), "npm")?;
    let bytes =
        modpkg_npm_registry_fetch::get_with_config(url.as_str(), cfg).map_err(|e| e.to_string())?;
    let data: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    npm_recommendation(NPM_VERSION, &data)
}
fn npm_recommendation(current: &str, data: &Value) -> Check {
    let latest = data["dist-tags"]["latest"]
        .as_str()
        .and_then(|s| SemVer::parse(s).ok())
        .ok_or("Missing npm latest version")?;
    if SemVer::parse(current).map_err(|_| "Invalid npm version")? >= latest {
        Ok(format!("current: v{current}, latest: v{latest}"))
    } else {
        Err(format!("Use npm v{latest}"))
    }
}
fn node(cfg: &Config) -> Check {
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
        .unwrap_or_else(|| SemVer::parse("0.0.0").unwrap());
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

#[cfg(test)]
#[path = "checks_upstream.rs"]
mod upstream;
