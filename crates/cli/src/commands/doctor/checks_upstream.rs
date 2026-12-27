//! Port of npm/cli test/lib/commands/doctor.js, with isolated mock probes.
#[cfg(unix)]
use super::super::permissions::{self, Files};
use super::*;
use serde_json::json;
use std::{cell::RefCell, ffi::OsString, fs, path::PathBuf};

struct Fixture {
    root: tempfile::TempDir,
    fault: &'static str,
}
impl Fixture {
    fn new(fault: &'static str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let d = root.path();
        fs::create_dir_all(d.join("cache/_cacache")).unwrap();
        fs::create_dir_all(d.join("tools")).unwrap();
        if fault != "global" {
            fs::create_dir_all(d.join("global/bin")).unwrap();
            fs::create_dir_all(d.join("global/lib/node_modules")).unwrap();
        }
        if fault != "local" {
            fs::create_dir_all(d.join("node_modules/.bin")).unwrap();
            fs::create_dir_all(d.join("node_modules/testDir")).unwrap();
            fs::write(d.join("node_modules/testDir/testFile"), "test contents").unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink("./testDir", d.join("node_modules/testLink")).unwrap();
        }
        let f = Self { root, fault };
        if fault != "git" {
            fs::write(f.git(), "").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(f.git(), fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        f
    }
    fn git(&self) -> PathBuf {
        self.root.path().join(if cfg!(windows) {
            "tools/git.exe"
        } else {
            "tools/git"
        })
    }
    fn bin(&self) -> PathBuf {
        self.root.path().join(if cfg!(windows) {
            "global"
        } else {
            "global/bin"
        })
    }
    fn run(&self, groups: &[&str], color: bool, silent: bool, success: bool) -> (String, String) {
        let d = self.root.path();
        let mut cli = std::collections::BTreeMap::from([
            ("prefix".to_owned(), d.join("global").display().to_string()),
            ("cache".to_owned(), d.join("cache").display().to_string()),
            ("loglevel".to_owned(), "info".to_owned()),
            (
                "color".to_owned(),
                if color { "always" } else { "false" }.into(),
            ),
        ]);
        if self.fault == "registry" {
            cli.insert("registry".into(), "http://some-other-url.npmjs.org/".into());
        }
        if self.fault == "proxy" {
            cli.insert("proxy".into(), "ssh://user:private@npmjs.org".into());
        }
        let cfg = Config::load_from(
            d,
            &[("HOME".into(), d.display().to_string())].into(),
            &cli,
            None,
        )
        .unwrap();
        let log = RefCell::new((String::new(), String::new()));
        let result = checkup(
            &cfg,
            &groups.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            silent,
            self,
            &|error, msg| {
                let mut pair = log.borrow_mut();
                let target = if error { &mut pair.1 } else { &mut pair.0 };
                target.push_str(msg);
                target.push('\n');
            },
        );
        let (out, logs) = log.into_inner();
        assert_eq!(success, result.is_ok(), "{result:?} {out} {logs}");
        if let Err(e) = result {
            assert!(e.contains(if silent { "Check logs" } else { "See above" }));
        }
        if silent {
            assert!(out.is_empty() && logs.is_empty())
        } else {
            assert!(logs.starts_with("mod info doctor Running checkup\n"));
        }
        (out.replace("\n\n", "\n"), logs)
    }
}
impl Probes for Fixture {
    fn ping(&self, _: &Config, _: &str) -> Result<(), PingFailure> {
        match self.fault {
            "proxy" => panic!("invalid proxy should prevent transport"),
            "404" => Err(PingFailure {
                code: Some("E404".into()),
                message: "404 Not Found - GET https://registry.npmjs.org/-/ping".into(),
            }),
            "TEST" | "exception" => Err(PingFailure {
                code: (self.fault == "TEST").then(|| "TEST".into()),
                message: "request to https://registry.npmjs.org/-/ping failed, reason: Test Error"
                    .into(),
            }),
            _ => Ok(()),
        }
    }
    fn npm(&self, _: &Config) -> Check {
        let latest = if self.fault == "npm" {
            "2.0.0"
        } else {
            "1.0.0"
        };
        npm_recommendation(
            "1.0.0",
            &json!({"name":"npm","dist-tags":{"latest":latest}}),
        )
    }
    fn node(&self, _: &Config) -> Check {
        let current = match self.fault {
            "lts" => "v0.0.1",
            "current" => "v2.0.0",
            _ => "v1.0.0",
        };
        recommendation(
            current,
            &[
                json!({"version":"v2.0.1","lts":false}),
                json!({"version":"v2.0.0","lts":false}),
                json!({"version":"v1.0.0","lts":"NpmTestium"}),
            ],
        )
    }
    fn path(&self) -> OsString {
        env::join_paths([self.root.path().join("tools"), self.bin()]).unwrap()
    }
    #[cfg(unix)]
    fn permissions(
        &self,
        r: &mut Report,
        cfg: &Config,
        prefix: &Path,
        perms: bool,
        cache: bool,
    ) -> Result<(), String> {
        permissions::run(r, cfg, prefix, perms, cache, self)
    }
}
#[cfg(unix)]
impl Files for Fixture {
    fn local_prefix(&self) -> Result<PathBuf, String> {
        Ok(self.root.path().to_owned())
    }
    fn owned(&self, meta: &fs::Metadata) -> bool {
        use std::os::unix::fs::MetadataExt;
        self.fault != "owner"
            || meta.ino()
                != fs::metadata(self.root.path().join("cache/_cacache"))
                    .unwrap()
                    .ino()
    }
    fn access(&self, _: &Path, _: rustix::fs::Access) -> bool {
        self.fault != "access"
    }
    fn entries(&self, path: &Path) -> std::io::Result<Vec<PathBuf>> {
        if self.fault == "readdir" {
            Err(std::io::ErrorKind::PermissionDenied.into())
        } else {
            permissions::Local.entries(path)
        }
    }
    fn verify(&self, _: &Path) -> Result<modpkg_cacache::IndexStats, String> {
        let mut stats = modpkg_cacache::IndexStats::default();
        match self.fault {
            "bad" => stats.content.bad_content_count = 1,
            "reclaimed" => stats.reclaimed_count = 1,
            "missing" => {
                stats.rejected_entries = 1;
                stats.missing_content = 1;
            }
            _ => return Ok(stats),
        }
        stats.content.verified_content = 2;
        Ok(stats)
    }
}

const PING: &str = "Connecting to the registry\nOk\n";
const VERSIONS: &str = "Checking npm version\nOk\ncurrent: v1.0.0, latest: v1.0.0\nChecking node version\nOk\ncurrent: v1.0.0, recommended: v1.0.0\n";
const REGISTRY: &str =
    "Checking configured npm registry\nOk\nusing default registry (https://registry.npmjs.org/)\n";
const FILES: &str = "Checking permissions on cached files (this may take awhile)\nOk\nChecking permissions on local node_modules (this may take awhile)\nOk\nChecking permissions on global node_modules (this may take awhile)\nOk\nChecking permissions on local bin folder\nOk\nChecking permissions on global bin folder\nOk\nVerifying cache contents (this may take awhile)\nOk\nverified 0 tarballs\n";

#[test]
fn all_clear() {
    let f = Fixture::new("");
    let files = if cfg!(windows) { "" } else { FILES };
    let expected = format!(
        "{PING}{VERSIONS}{REGISTRY}Checking for git executable in PATH\nOk\n{}\nChecking for global bin folder in PATH\nOk\n{}\n{files}",
        f.git().display(),
        f.bin().display()
    );
    for color in [true, false] {
        let (out, logs) = f.run(&[], color, false, true);
        assert_eq!(
            out,
            if color {
                expected.replace("\nOk\n", "\n\x1b[32mOk\x1b[39m\n")
            } else {
                expected.clone()
            }
        );
        assert!(
            logs.contains("Pinging registry")
                && logs.contains("Getting npm package information")
                && logs.contains("Getting Node.js release information")
                && logs.contains("Finding git in your PATH")
        );
        assert_eq!(logs.contains("verifyCachedFiles"), !cfg!(windows));
        assert!(!logs.contains("mod warn") && !logs.contains("mod error"));
    }
    f.run(&[], false, true, true);
    Fixture::new("404").run(&["ping"], false, true, false);
}

#[test]
fn versions_and_registry() {
    let f = Fixture::new("");
    let (out, logs) = f.run(&["versions"], false, false, true);
    assert_eq!(out, VERSIONS);
    assert!(!logs.contains("Pinging") && !logs.contains("Finding"));
    let (out, logs) = f.run(&["registry"], false, false, true);
    assert_eq!(out, format!("{PING}{REGISTRY}"));
    assert!(logs.contains("Pinging") && !logs.contains("Getting npm"));
}
#[test]
fn ping_errors() {
    for color in [false, true] {
        let (out, logs) = Fixture::new("404").run(&[], color, false, false);
        let text = "404 404 Not Found - GET https://registry.npmjs.org/-/ping";
        assert!(out.contains(&if color {
            format!("\x1b[31mNot ok\x1b[39m\n\x1b[36m{text}\x1b[39m")
        } else {
            format!("Not ok\n{text}")
        }));
        assert_eq!(out.matches("Not ok").count(), 1);
        assert!(logs.contains("Finding git") && logs.contains("Pinging registry"));
    }
    for code in ["TEST", "exception"] {
        let (out, _) = Fixture::new(code).run(&[], false, false, false);
        assert!(out.starts_with("Connecting to the registry\nNot ok\nrequest to https://registry.npmjs.org/-/ping failed, reason: Test Error\nChecking npm version"));
    }
}
#[test]
fn diagnostics() {
    for (fault, message) in [
        ("npm", "Use npm v2.0.0"),
        ("lts", "Use node v1.0.0 (current: v0.0.1)"),
        ("current", "Use node v2.0.1 (current: v2.0.0)"),
        (
            "registry",
            "Try `npm config set registry=https://registry.npmjs.org/`",
        ),
        ("git", "Error: Install git and ensure it's in your PATH."),
    ] {
        let (out, logs) = Fixture::new(fault).run(&[], false, false, false);
        assert_eq!(out.matches("Not ok").count(), 1, "{out}");
        assert!(out.contains(&format!("Not ok\n{message}\n")), "{out}");
        assert_eq!(logs.contains("getGitPath"), fault == "git");
    }
}
#[test]
fn proxy_error_redacts() {
    let (out, logs) = Fixture::new("proxy").run(&[], false, false, false);
    assert_eq!(
        out.matches("Invalid protocol `ssh:` connecting to proxy `npmjs.org`")
            .count(),
        3,
        "{out}"
    );
    assert!(!out.contains("private") && !logs.contains("private"));
}
#[cfg(unix)]
#[test]
fn permissions_errors() {
    let (out, logs) = Fixture::new("local").run(&[], false, false, true);
    assert!(out.ends_with(FILES) && !logs.contains("mod warn"));
    for (fault, message, n) in [
        ("global", "error getting info for", 2),
        ("owner", "should be owner of", 1),
        ("access", "Missing permissions on", 5),
        ("readdir", "error reading directory", 5),
    ] {
        let (out, logs) = Fixture::new(fault).run(&[], false, false, false);
        assert_eq!(logs.matches(message).count(), n, "{logs}");
        assert_eq!(
            out.matches("Not ok\nCheck the permissions").count(),
            n,
            "{out}"
        );
        assert!(out.ends_with("verified 0 tarballs\n"));
    }
}
#[cfg(unix)]
#[test]
fn cache_issues() {
    for (fault, message) in [
        ("bad", "Corrupted content removed: 1"),
        ("reclaimed", "Content garbage-collected: 1 (0 bytes)"),
        ("missing", "Missing content: 1"),
    ] {
        let (out, logs) = Fixture::new(fault).run(&[], false, false, true);
        assert!(out.ends_with("verified 2 tarballs\n"));
        assert_eq!(
            logs.matches("mod warn doctor verifyCachedFiles").count(),
            2,
            "{logs}"
        );
        assert!(
            logs.contains(message)
                && logs.contains("Cache issues have been fixed")
                && logs.contains("\"verifiedContent\": 2")
        );
    }
}
