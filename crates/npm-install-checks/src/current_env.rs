//! npm-install-checks/lib/current-env.js, mapped to Rust host names.
#[derive(Clone, Copy, Debug)]
pub struct Environment<'a> {
    pub os: &'a str,
    pub cpu: &'a str,
    pub libc: Option<&'a str>,
}

// current-env.js reads process.arch. Node's configure.py and node.gyp
// include the MIPS byte order in NODE_ARCH and use loong64 for LoongArch.
fn node_arch(arch: &str, little_endian: bool) -> &str {
    match arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        "powerpc" => "ppc",
        "powerpc64" => "ppc64",
        "loongarch64" => "loong64",
        "mips" if little_endian => "mipsel",
        "mips64" if little_endian => "mips64el",
        other => other,
    }
}

fn node_os(os: &str) -> &str {
    match os {
        "macos" => "darwin",
        "windows" => "win32",
        "solaris" | "illumos" => "sunos",
        other => other,
    }
}

impl Environment<'static> {
    pub fn current() -> Self {
        let os = node_os(std::env::consts::OS);
        let cpu = node_arch(std::env::consts::ARCH, cfg!(target_endian = "little"));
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

impl Environment<'_> {
    /// Project current-env.js devEngines using caller-supplied versions.
    /// Leave deferred probes absent so CLI checks can obtain node and OS
    /// versions only when a constraint or diagnostic actually needs them.
    pub fn dev_engines(
        self,
        npm_version: Option<&str>,
        node_version: Option<&str>,
        os_version: Option<&str>,
    ) -> serde_json::Value {
        let env = super::platform_defaults(self);
        let mut current = serde_json::json!({
            "cpu": {"name":env.cpu},
            "libc": {},
            "os": {"name":env.os},
            "packageManager": {"name":"npm"},
            "runtime": {"name":"node"}
        });
        // libc() returns undefined outside Linux, but a failed Linux
        // detection returns null. Only the latter survives JSON.stringify.
        if env.os == "linux" || env.libc.is_some() {
            current["libc"]["name"] = env.libc.into();
        }
        for (key, version) in [
            ("os", os_version),
            ("packageManager", npm_version),
            ("runtime", node_version),
        ] {
            if let Some(version) = version {
                current[key]["version"] = version.into();
            }
        }
        current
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
    if super::truthy(&report["header"]["glibcVersionRuntime"]) {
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

// npm/npm-install-checks 510a6fff lib/current-env.js os() reads
// process.platform. Node v24.12.0 tools/gyp/pylib/gyp/common.py maps
// SunOS (including SmartOS) to solaris and node.gypi emits "sunos".
#[test]
fn os_names_match_the_node_platform() {
    for (os, expected) in [
        ("illumos", "sunos"),
        ("solaris", "sunos"),
        ("macos", "darwin"),
        ("windows", "win32"),
        ("linux", "linux"),
        ("freebsd", "freebsd"),
    ] {
        assert_eq!(node_os(os), expected);
    }
}

// npm/npm-install-checks 510a6fff lib/current-env.js cpu() and
// nodejs/node v24.12.0 configure.py target architecture detection.
#[test]
fn cpu_names_match_the_node_target_architecture() {
    for (arch, little, expected) in [
        ("x86_64", true, "x64"),
        ("aarch64", true, "arm64"),
        ("powerpc64", true, "ppc64"),
        ("loongarch64", true, "loong64"),
        ("mips", false, "mips"),
        ("mips", true, "mipsel"),
        ("mips64", true, "mips64el"),
        ("riscv64", true, "riscv64"),
    ] {
        assert_eq!(node_arch(arch, little), expected);
    }
}

// npm/npm-install-checks 510a6fff test/check-dev-engines.js "noop options"
// and "default options", plus lib/current-env.js devEngines projections.
#[test]
fn current_dev_engines_distinguish_unavailable_and_unknown_libc() {
    use serde_json::json;

    let env = Environment {
        cpu: "arm64",
        os: "darwin",
        libc: None,
    };
    let current = env.dev_engines(Some("11.0.0"), Some("v24.0.0"), Some("24.0.0"));
    assert_eq!(
        current,
        json!({
            "cpu":{"name":"arm64"}, "libc":{}, "os":{"name":"darwin","version":"24.0.0"},
            "packageManager":{"name":"npm","version":"11.0.0"},
            "runtime":{"name":"node","version":"v24.0.0"}
        })
    );
    for wanted in [json!({}), json!({"runtime":[]})] {
        let issues = super::check_dev_engines(&wanted, &current, Default::default()).unwrap();
        assert!(issues.is_empty());
    }
    let linux = Environment { os: "linux", ..env };
    let deferred = linux.dev_engines(None, None, None);
    assert_eq!(deferred["libc"], json!({"name":null}));
    assert_eq!(deferred["runtime"], json!({"name":"node"}));
    let musl = Environment {
        libc: Some("musl"),
        ..linux
    };
    assert_eq!(musl.dev_engines(None, None, None)["libc"]["name"], "musl");
}
