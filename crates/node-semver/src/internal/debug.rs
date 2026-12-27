//! NODE_DEBUG support for the node-semver diagnostic channel.
use std::sync::OnceLock;

pub fn debug(message: impl std::fmt::Display) {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    if *ENABLED.get_or_init(|| {
        std::env::var("NODE_DEBUG").is_ok_and(|s| {
            s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|word| word.eq_ignore_ascii_case("semver"))
        })
    }) {
        eprintln!("SEMVER {message}");
    }
}
