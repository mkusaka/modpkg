// npm-install-checks/test/check-platform.js, platform and override cases.
use modpkg_npm_install_checks::{Environment, check_platform};
use serde_json::json;

#[test]
fn check_platform_cases() {
    let host = Environment::current();
    for pkg in [
        json!({"cpu":"enten-cpu","os":"any"}),
        json!({"cpu":"any","os":"enten-os"}),
        json!({"cpu":"enten-cpu"}),
        json!({"os":"enten-os"}),
        json!({"cpu":["enten-cpu"],"os":["enten-os"]}),
        json!({"cpu":"any","os":format!("!{}",host.os)}),
    ] {
        assert_eq!(
            check_platform(&pkg, false, host).unwrap_err().code,
            "EBADPLATFORM"
        );
    }
    for pkg in [
        json!({}),
        json!({"cpu":"any","os":"any"}),
        json!({"cpu":"!enten-cpu","os":"!enten-os"}),
    ] {
        check_platform(&pkg, false, host).unwrap();
    }
    check_platform(&json!({"cpu":"enten-cpu","os":"any"}), true, host).unwrap();
}

#[test]
fn overridden_environment() {
    let env = Environment {
        os: "enten-os",
        cpu: "enten-cpu",
        libc: Some("enten-libc"),
    };
    for pkg in [
        json!({"cpu":"any","os":"enten-os"}),
        json!({"os":"any","cpu":"enten-cpu"}),
        json!({"cpu":"enten-cpu","libc":"enten-libc"}),
    ] {
        check_platform(&pkg, false, env).unwrap();
        assert_eq!(
            check_platform(
                &pkg,
                false,
                Environment {
                    os: "another-os",
                    cpu: "another-cpu",
                    libc: Some("another-libc")
                }
            )
            .unwrap_err()
            .code,
            "EBADPLATFORM"
        );
    }
    for libc in ["musl", "glibc"] {
        assert_eq!(
            check_platform(
                &json!({"libc":libc}),
                false,
                Environment {
                    os: "darwin",
                    libc: None,
                    ..env
                }
            )
            .unwrap_err()
            .code,
            "EBADPLATFORM"
        );
    }
}
