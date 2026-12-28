//! Port npm/cli test/lib/commands/publish.js:28,63 and stage/index.js:243.
//! The caller binds the exact registry on the CLI or in their user config.
#![cfg(target_os = "linux")]

use std::process::Command;

fn check(case: &str) {
    let result = Command::new("python3")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["../../tools/publish-scoped.py", env!("CARGO_BIN_EXE_mod")])
        .arg(case)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{case}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn scoped_publish_config_and_hooks() {
    check("publish");
}

#[test]
fn scoped_prepare_adds_publish_config() {
    check("prepare");
}

#[test]
fn scoped_stage_preserves_publish_config() {
    check("stage");
}

#[test]
fn scoped_destination_cannot_be_rebound() {
    check("reject");
}

// npm/cli test/lib/commands/unpublish.js:424,489,519. The upload and
// deletion fixtures share a CA generator, never a registry instance.
#[test]
fn unpublish_with_local_publish_config() {
    check("unpublish-local");
}

#[test]
fn unpublish_with_named_publish_config() {
    check("unpublish-named");
}

#[test]
fn unpublish_another_package_with_scope_mapping() {
    check("unpublish-scope");
}

// npm/cli test/lib/commands/publish.js:726. Check default registry routing
// without a transport. Only the ephemeral TLS server receives an upload.
#[test]
fn basic_auth_for_default_registry() {
    use modpkg_config::{Config, Source};
    use modpkg_npm_registry_fetch::{endpoint, get_auth};
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let basic = "dGVzdC11c2VyOnRlc3QtcGFzc3dvcmQ=";
    std::fs::write(
        tmp.path().join(".npmrc"),
        format!("//registry.npmjs.org/:_auth={basic}\n"),
    )
    .unwrap();
    let env = [
        ("HOME".to_owned(), tmp.path().display().to_string()),
        (
            "npm_config_globalconfig".to_owned(),
            tmp.path().join("global.npmrc").display().to_string(),
        ),
    ]
    .into_iter()
    .collect();
    let config = Config::load_from(&project, &env, &Default::default(), None).unwrap();
    assert_eq!(config.source("registry"), Some(Source::Default));
    let base = config.registry_for("@npmcli/test-package");
    assert_eq!(base, "https://registry.npmjs.org/");
    let target = endpoint(base, "@npmcli%2ftest-package").unwrap();
    let auth = get_auth(target.as_str(), &config).unwrap().unwrap();
    assert!(auth.is_sensitive());
    assert_eq!(auth.to_str().unwrap(), format!("Basic {basic}"));
    assert!(
        get_auth("https://other.invalid/@npmcli%2ftest-package", &config)
            .unwrap()
            .is_none()
    );
    check("default-basic");
}

#[test]
fn user_registry_with_exact_credentials() {
    for case in [
        "publish",
        "prepare",
        "stage",
        "unpublish-local",
        "unpublish-named",
        "unpublish-scope",
    ] {
        check(&format!("user-{case}"));
    }
}
