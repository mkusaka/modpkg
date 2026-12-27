//! Debug assertions and line prefixes from @npmcli/arborist/lib/debug.js.
use std::io::IsTerminal;
use std::path::Path;

#[derive(Clone, Copy)]
pub struct Debug {
    enabled: bool,
    tty: bool,
}

impl Debug {
    pub fn current() -> Self {
        Self::new(
            |key| std::env::var(key).ok(),
            std::env::current_dir().is_ok_and(|dir| dir == Path::new(env!("CARGO_MANIFEST_DIR"))),
            std::io::stderr().is_terminal(),
        )
    }

    pub fn new(env: impl Fn(&str) -> Option<String>, in_project: bool, tty: bool) -> Self {
        let explicit = env("ARBORIST_DEBUG");
        let enabled = explicit.as_deref() != Some("0")
            && (explicit.as_deref() == Some("1")
                || in_project
                || env("NODE_DEBUG").is_some_and(|names| {
                    names
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .any(|s| s == "arborist")
                })
                || (env("npm_package_name").as_deref() == Some("@npmcli/arborist")
                    && matches!(
                        env("npm_lifecycle_event").as_deref(),
                        Some("test" | "snap")
                    )));
        Self { enabled, tty }
    }

    pub fn check<T>(&self, check: impl FnOnce() -> T) -> Option<T> {
        self.enabled.then(check)
    }

    pub fn log(&self, label: &str, message: &str, emit: impl FnOnce(&str)) {
        self.check(|| {
            let label = if self.tty {
                format!("\x1b[31m{label}\x1b[39m")
            } else {
                label.to_string()
            };
            let prefix = format!("\n{} {label} ", std::process::id());
            let body = message.trim().replace('\n', &prefix);
            emit(format!("{prefix}{body}").trim());
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled() {
        let debug = Debug::new(|_| Some("0".into()), true, true);
        debug.check(|| panic!());
        debug.log("hello", "", |_| panic!());
    }

    #[test]
    fn outside_project() {
        let debug = Debug::new(|_| None, false, false);
        debug.check(|| panic!());
        debug.log("hello", "", |_| panic!());
    }

    fn capture(tty: bool, label: &str) {
        let debug = Debug::new(|_| None, true, tty);
        assert_eq!(debug.check(|| 1), Some(1));
        let mut text = String::new();
        debug.log("hello", "", |s| text.push_str(s));
        let prefix = format!("{} {label}", std::process::id());
        assert_eq!(text, prefix);
        debug.log("hello", " a\nb ", |s| {
            assert_eq!(s, format!("{prefix} a\n{prefix} b"));
        });
    }

    #[test]
    fn plain() {
        capture(false, "hello");
    }

    #[test]
    fn terminal() {
        capture(true, "\x1b[31mhello\x1b[39m");
    }

    fn enabled(vars: &[(&str, &str)]) -> bool {
        let read = |key: &str| {
            vars.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.to_string())
        };
        Debug::new(read, false, false).check(|| true).is_some()
    }

    #[test]
    fn node_debug() {
        assert!(enabled(&[("NODE_DEBUG", "fooo, bar, arborist, etc")]));
        assert!(!enabled(&[("NODE_DEBUG", "arborist_extra")]));
    }

    #[test]
    fn explicit() {
        assert!(enabled(&[("ARBORIST_DEBUG", "1")]));
    }

    fn lifecycle(event: &str) {
        assert!(enabled(&[
            ("npm_package_name", "@npmcli/arborist"),
            ("npm_lifecycle_event", event),
        ]));
    }

    #[test]
    fn testing() {
        lifecycle("test");
    }

    #[test]
    fn snapshots() {
        lifecycle("snap");
    }
}
