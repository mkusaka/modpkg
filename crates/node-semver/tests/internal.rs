//! Ports from node-semver/test/internal/{parse-options,debug}.js.
use modpkg_node_semver::Options;
#[test]
fn falsey_flags() {
    for opts in [
        Options::from(None),
        Options::from(false),
        Options::from(0),
        Options::from(""),
        Options::from(f64::NAN),
    ] {
        assert_eq!(opts, Options::default());
    }
}
#[test]
fn truthy_flags() {
    for opts in [
        Options::from("hello"),
        Options::from(true),
        Options::from(1),
    ] {
        assert_eq!(
            opts,
            Options {
                loose: true,
                include_prerelease: false
            }
        );
    }
}

fn check_debug(test: &str, env: &str, expected: &str) {
    if std::env::var_os("MODPKG_SEMVER_DEBUG_CHILD").is_some() {
        modpkg_node_semver::debug("hello, world");
        return;
    }
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .env("MODPKG_SEMVER_DEBUG_CHILD", "1")
        .env("NODE_DEBUG", env)
        .args(["--exact", test, "--nocapture"])
        .output()
        .unwrap();
    assert_eq!(child.status.code(), Some(0));
    assert_eq!(child.stderr, expected.as_bytes());
}
#[test]
fn without_env() {
    check_debug("without_env", "", "");
}
#[test]
fn with_env() {
    check_debug("with_env", "semver", "SEMVER hello, world\n");
}
