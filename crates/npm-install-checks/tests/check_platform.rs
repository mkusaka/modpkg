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

// npm-install-checks v9.0.0 test/check-platform.js: "no opinions".
#[test]
fn no_opinions_skips_only_falsy_platform_fields() {
    let env = Environment {
        os: "linux",
        cpu: "x64",
        libc: None,
    };
    for pkg in [json!({}), json!({"os":"","cpu":false,"libc":0})] {
        check_platform(&pkg, false, env).unwrap();
    }
    for pkg in [
        json!({"os":[""]}),
        json!({"libc":[]}),
        json!({"os":"","cpu":"arm64"}),
    ] {
        assert_eq!(
            check_platform(&pkg, false, env).unwrap_err().code,
            "EBADPLATFORM"
        );
    }
}

// npm-install-checks 510a6fff test/check-platform.js, "wrong libc with overridden libc".
// Repeat with a matching CPU so only the libc constraint can cause the error.
#[test]
fn wrong_libc_with_overridden_libc() {
    let pkg = json!({"cpu":"enten-cpu","os":"any","libc":"enten-libc"});
    for cpu in ["", "enten-cpu"] {
        let env = Environment {
            os: "",
            cpu,
            libc: Some("another-libc"),
        };
        let err = check_platform(&pkg, false, env).unwrap_err();
        assert_eq!(err.code, "EBADPLATFORM");
        assert_eq!(*err.required, pkg);
    }
}

#[test]
fn empty_platform_overrides_use_the_effective_os() {
    let host = Environment::current();
    let env = Environment {
        os: "",
        cpu: "",
        libc: Some(""),
    };
    let pkg = json!({"os":host.os,"cpu":host.cpu,"libc":host.libc});
    check_platform(&pkg, false, env).unwrap();
    let other = Environment {
        os: "darwin",
        ..env
    };
    let err = check_platform(&json!({"libc":"any"}), false, other).unwrap_err();
    assert_eq!(err.code, "EBADPLATFORM");
    assert!(err.platform_message("pkg", other).contains("undefined"));
}

// npm/cli 7acc3775 test/lib/utils/error-message.js "omits keys with no
// required value" and npm-install-checks/lib/current-env.js libc().
#[test]
fn platform_messages_distinguish_unknown_and_unavailable_libc() {
    for (os, actual, label) in [
        ("linux", r#"{"libc":null}"#, "null"),
        ("darwin", "{}", "undefined"),
    ] {
        let env = Environment {
            os,
            cpu: "x64",
            libc: None,
        };
        let pkg = json!({"libc":["musl","glibc"],"cpu":[]});
        let error = check_platform(&pkg, false, env).unwrap_err();
        let summary = r#"Unsupported platform for pkg: wanted {"libc":"musl,glibc"}"#;
        assert_eq!(
            error.platform_message("pkg", env),
            format!("{summary} (current: {actual})\nValid libc:  musl,glibc\nActual libc: {label}")
        );
    }
}

// npm/cli 7acc3775 lib/utils/error-message.js EBADPLATFORM removes
// undefined keys and empty arrays, retaining authored falsy values.
#[test]
fn platform_errors_preserve_written_requirements_and_omit_missing_keys() {
    let env = Environment {
        os: "linux",
        cpu: "x64",
        libc: Some("glibc"),
    };
    for value in [json!(null), json!(false), json!(0), json!("")] {
        let pkg = json!({"os":value,"cpu":"arm64","name":"demo"});
        let error = check_platform(&pkg, false, env).unwrap_err();
        let expected = json!({"os":value,"cpu":"arm64"});
        assert_eq!(*error.required, expected);
        let message = error.platform_message("demo", env);
        assert!(message.contains(&format!("wanted {expected}")));
        assert!(message.contains(r#"(current: {"os":"linux","cpu":"x64"})"#));
        assert!(!message.contains("libc"));
    }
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

use modpkg_npm_install_checks::current_env::{LibcDetector, family_from_report};

fn libc_matches(libc: Option<&str>, requirement: &str, should_pass: bool) {
    let env = Environment {
        os: "linux",
        cpu: "x64",
        libc,
    };
    let result = check_platform(&json!({"libc":requirement}), false, env);
    if should_pass {
        result.unwrap()
    } else {
        assert_eq!(result.unwrap_err().code, "EBADPLATFORM");
    }
}

#[test]
fn glibc() {
    let cache = LibcDetector::new();
    let detected = cache.detect(
        "linux",
        || Some(b"this ldd file contains GNU C Library".to_vec()),
        || panic!(),
    );
    libc_matches(detected, "glibc", true);
    libc_matches(
        cache.detect("linux", || panic!(), || panic!()),
        "glibc",
        true,
    );
    for report in [json!({}), json!({"header":{}})] {
        libc_matches(
            LibcDetector::new().detect("linux", || None, || family_from_report(&report)),
            "glibc",
            false,
        );
    }
    let cache = LibcDetector::new();
    let detected = cache.detect(
        "linux",
        || None,
        || family_from_report(&json!({"header":{"glibcVersionRuntime":"1"}})),
    );
    libc_matches(detected, "glibc", true);
    libc_matches(cache.detect("linux", || None, || panic!()), "glibc", true);
    libc_matches(detected, "musl", false);
    let unknown =
        LibcDetector::new().detect("linux", || Some(b"unsupported".to_vec()), || panic!());
    libc_matches(unknown, "glibc", false);
}

// npm-install-checks 510a6fff test/check-platform.js, "allows glibc on glibc"
// and "allows musl on musl as ld-musl-", combined to check report precedence.
#[test]
fn glibc_runtime_marker_precedes_shared_objects() {
    for (marker, expected) in [
        (json!("1"), "glibc"),
        (json!(1), "glibc"),
        (json!(true), "glibc"),
        (json!({}), "glibc"),
        (json!([]), "glibc"),
        (json!(false), "musl"),
        (json!(null), "musl"),
        (json!(0), "musl"),
        (json!(""), "musl"),
    ] {
        let report = json!({
            "header": {"glibcVersionRuntime": marker},
            "sharedObjects": ["ld-musl-foo"]
        });
        assert_eq!(family_from_report(&report), Some(expected), "{report}");
    }
}

#[test]
fn musl() {
    let detected = LibcDetector::new().detect(
        "linux",
        || Some(b"this ldd file contains musl".to_vec()),
        || panic!(),
    );
    libc_matches(detected, "musl", true);
    for (report, expected) in [
        (json!({}), false),
        (json!({"sharedObjects":{}}), false),
        (json!({"sharedObjects":[]}), false),
        (json!({"sharedObjects":["ld-musl-foo"]}), true),
        (json!({"sharedObjects":["libc.musl-"]}), true),
    ] {
        let detected = LibcDetector::new().detect("linux", || None, || family_from_report(&report));
        libc_matches(detected, "musl", expected);
        libc_matches(detected, "glibc", false);
    }
}
