//! Opt-in npm update checks from npm/cli lib/cli/update-notifier.js.
//! The caller supplies npm and Node versions and the metadata source. This
//! module never starts a background worker or probes a registry on startup.
use modpkg_config::Config;
use modpkg_node_semver::SemVer;
use modpkg_npm_pick_manifest::{Options, pick_manifest_with_key};
use serde_json::Value;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const DAY: Duration = Duration::from_secs(86_400);
const MARKER: &str = "_update-notifier-last-checked";

pub struct Check<'a> {
    pub version: &'a str,
    pub node: &'a str,
    pub ci: bool,
    pub command: &'a str,
    pub argv: &'a [&'a str],
}

pub struct Notification {
    text: String,
    marker: PathBuf,
    silent: bool,
    verbose: bool,
}

impl Check<'_> {
    pub fn check(
        &self,
        config: &Config,
        packument: impl FnMut(&str) -> Option<Value>,
    ) -> Option<Notification> {
        self.check_at(
            config,
            SystemTime::now(),
            |file| fs::symlink_metadata(file)?.modified(),
            packument,
        )
    }

    pub fn check_at(
        &self,
        config: &Config,
        now: SystemTime,
        modified: impl FnOnce(&Path) -> io::Result<SystemTime>,
        mut packument: impl FnMut(&str) -> Option<Value>,
    ) -> Option<Notification> {
        let location = config.get("location");
        let global = config.get("global") == Some("true") || location == Some("global");
        let npm_spec = |arg: &&str| *arg == "npm" || arg.starts_with("npm@");
        let updating = global
            && matches!(self.command, "install" | "update")
            && self.argv.iter().any(npm_spec);
        let disabled = config.get("update-notifier") == Some("false");
        if self.ci || config.offline() || updating || disabled {
            return None;
        }
        let current = SemVer::parse(self.version).ok()?;
        let marker = config.cache().parent()?.join(MARKER);
        if let Ok(last) = modified(&marker)
            && now.duration_since(last).unwrap_or_default() <= DAY
        {
            return None;
        }
        let options = Options {
            node_version: Some(self.node.to_owned()),
            npm_version: Some(self.version.to_owned()),
            ..Default::default()
        };
        let mut select = |spec: &str| {
            let data = packument("npm")?;
            if data["name"] != "npm" {
                return None;
            }
            let (key, manifest) = pick_manifest_with_key(&data, spec, &options).ok()?;
            if manifest["version"].as_str()? != key {
                return None;
            }
            SemVer::parse(&key).ok()
        };
        let latest = if current.prerelease.is_empty() {
            let tagged = select("*")?;
            if current > tagged {
                select(&format!("^{current}"))?
            } else {
                tagged
            }
        } else {
            select(&format!("^{current}"))?
        };
        if latest <= current {
            return None;
        }
        let level = config.get("loglevel");
        Some(Notification {
            text: message(&current, &latest, config.get("color") == Some("always")),
            marker,
            silent: level == Some("silent"),
            verbose: matches!(level, Some("verbose" | "silly")),
        })
    }
}

fn message(current: &SemVer, latest: &SemVer, color: bool) -> String {
    let (kind, code) = if latest.major != current.major {
        ("major", 31)
    } else if latest.minor != current.minor {
        ("minor", 33)
    } else if latest.patch != current.patch {
        ("patch", 36)
    } else {
        ("prerelease", 36)
    };
    let paint = |s: &str, start, end| {
        if color {
            format!("\x1b[{start}m{s}\x1b[{end}m")
        } else {
            s.to_owned()
        }
    };
    let link = format!("https://github.com/npm/cli/releases/tag/v{latest}");
    let command = format!("npm install -g npm@{latest}");
    format!(
        "\nNew {} version of npm available! {} -> {}\nChangelog: {}\nTo update run: {}\n",
        paint(kind, code, 39),
        paint(&current.to_string(), code, 39),
        paint(&latest.to_string(), 34, 39),
        paint(&link, 34, 39),
        paint(&command, 4, 24)
    )
}

impl Notification {
    pub fn message(&self) -> &str {
        &self.text
    }

    /// Only consume the throttle after output drains or is explicitly silenced.
    pub fn deliver(self, stderr: &mut impl Write) -> io::Result<()> {
        if !self.silent {
            stderr.write_all(self.text.as_bytes())?;
        }
        stderr.flush()?;
        if let Err(error) = self.record()
            && self.verbose
        {
            let detail = crate::error_message::terminal(&error.to_string()).into_owned();
            writeln!(
                stderr,
                "mod verbose update-notifier could not record notification timestamp: {detail}"
            )?;
        }
        Ok(())
    }

    fn record(&self) -> io::Result<()> {
        let dir = self.marker.parent().ok_or(io::ErrorKind::InvalidInput)?;
        if dir.is_symlink() {
            return Err(io::Error::other("Unexpected cache directory link"));
        }
        fs::create_dir_all(dir)?;
        if let Ok(meta) = self.marker.symlink_metadata()
            && (!meta.is_file() || meta.len() != 0)
        {
            return Err(io::Error::other("Unexpected notification marker"));
        }
        tempfile::NamedTempFile::new_in(dir)?.persist(&self.marker)?;
        Ok(())
    }
}
