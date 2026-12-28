//! Extend npm/cli@7acc37758c66bd6c7fb04d80e21b61c2e886a71a
//! test/lib/commands/whoami.js with an offline Basic username fixture.
use std::process::Command;

#[test]
fn ignores_operands_and_preserves_registry_before_terminator() {
    let tmp = tempfile::tempdir().unwrap();
    let user = tmp.path().join("user.npmrc");
    std::fs::write(
        &user,
        "//registry.invalid/:username=fixture\n//registry.invalid/:_password=Zm9v\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(tmp.path())
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .args(["whoami", "ignored", "--json", "--offline", "--userconfig"])
        .arg(user)
        .args([
            "--registry=https://registry.invalid/",
            "--",
            "--registry=https://other.invalid/",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"\"fixture\"\n");
}

// npm/cli@7acc37758c66bd6c7fb04d80e21b61c2e886a71a lib/utils/error-message.js
// The "need auth" label belongs only to the terminal, including on advice.
#[test]
fn missing_identity_uses_the_same_report_in_silent_and_normal_json_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let user = tmp.path().join("empty.npmrc");
    std::fs::write(&user, "").unwrap();
    for silent in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(tmp.path())
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .args(["whoami", "--offline", "--json", "--userconfig"])
            .arg(&user)
            .arg("--registry=https://registry.invalid/");
        if silent {
            cmd.arg("--silent");
        }
        let out = cmd.output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let summary = "This command requires you to be logged in.";
        let detail = "You need to authorize this machine using `mod login`";
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
            serde_json::json!({
                "error": {"code":"ENEEDAUTH", "summary":summary, "detail":detail}
            })
        );
        if silent {
            assert!(out.stderr.is_empty(), "{out:?}");
        } else {
            let err = String::from_utf8(out.stderr).unwrap();
            let errors = err.lines().filter(|s| s.starts_with("mod error "));
            let rows: Vec<_> = errors
                .filter(|s| !s.starts_with("mod error A complete log"))
                .collect();
            assert_eq!(
                rows,
                [
                    "mod error code ENEEDAUTH".to_string(),
                    format!("mod error need auth {summary}"),
                    format!("mod error need auth {detail}"),
                ]
            );
        }
    }
}
