//! npm-install-checks/lib/current-env.js, mapped to Rust host names.
#[derive(Clone, Copy, Debug)]
pub struct Environment<'a> {
    pub os: &'a str,
    pub cpu: &'a str,
    pub libc: Option<&'a str>,
}

impl Environment<'static> {
    pub fn current() -> Self {
        let os = match std::env::consts::OS {
            "macos" => "darwin",
            "windows" => "win32",
            "solaris" => "sunos",
            other => other,
        };
        let cpu = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            "x86" => "ia32",
            "powerpc" => "ppc",
            "powerpc64" => "ppc64",
            other => other,
        };
        static CACHE: LibcDetector = LibcDetector::new();
        let libc = CACHE.detect(
            os,
            || std::fs::read("/usr/bin/ldd").ok(),
            || {
                // A native process does not have Node's process.report. The
                // target environment identifies the linked libc if ldd is absent.
                match () {
                    _ if cfg!(target_env = "musl") => Some("musl"),
                    _ if cfg!(target_env = "gnu") => Some("glibc"),
                    _ => None,
                }
            },
        );
        Self { os, cpu, libc }
    }
}

/// Cache both recognized and unknown libc families, as in current-env.js.
/// A report is only consulted when /usr/bin/ldd could not be read.
#[derive(Default)]
pub struct LibcDetector(std::sync::OnceLock<Option<&'static str>>);

impl LibcDetector {
    pub const fn new() -> Self {
        Self(std::sync::OnceLock::new())
    }

    pub fn detect(
        &self,
        os: &str,
        read_ldd: impl FnOnce() -> Option<Vec<u8>>,
        fallback: impl FnOnce() -> Option<&'static str>,
    ) -> Option<&'static str> {
        if os != "linux" {
            return None;
        }
        *self.0.get_or_init(|| {
            let Some(bytes) = read_ldd() else {
                return fallback();
            };
            let text = String::from_utf8_lossy(&bytes);
            if text.contains("musl") {
                Some("musl")
            } else if text.contains("GNU C Library") {
                Some("glibc")
            } else {
                None
            }
        })
    }
}

/// Decode a supplied Node diagnostic report without executing Node.
pub fn family_from_report(report: &serde_json::Value) -> Option<&'static str> {
    if report["header"]["glibcVersionRuntime"]
        .as_str()
        .is_some_and(|s| !s.is_empty())
    {
        Some("glibc")
    } else if report["sharedObjects"].as_array().is_some_and(|objects| {
        objects
            .iter()
            .filter_map(|v| v.as_str())
            .any(|s| s.contains("libc.musl-") || s.contains("ld-musl-"))
    }) {
        Some("musl")
    } else {
        None
    }
}
