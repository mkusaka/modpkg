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
