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
        let libc = if os == "linux" {
            let ldd = std::fs::read("/usr/bin/ldd").unwrap_or_default();
            let text = String::from_utf8_lossy(&ldd);
            if text.contains("musl") {
                Some("musl")
            } else if text.contains("GNU C Library") {
                Some("glibc")
            } else if cfg!(target_env = "musl") {
                Some("musl")
            } else if cfg!(target_env = "gnu") {
                Some("glibc")
            } else {
                None
            }
        } else {
            None
        };
        Self { os, cpu, libc }
    }
}
