//! npm/cli fund.openFundingUrl uses the installed tree at npm.prefix.
use serde_json::{Value, json};
use std::{fs, process::Command};

fn invoke(mut cmd: Command, args: &[&str]) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let member = root.join("packages/member");
    fs::create_dir_all(member.join("src")).unwrap();
    fs::write(root.join(".npmrc"), "which=2\n").unwrap();
    fs::write(member.join(".npmrc"), "which=1\n").unwrap();
    for (dir, name) in [
        ("", "app"),
        ("packages/member", "member"),
        ("node_modules/demo", "demo"),
        ("other", "other"),
    ] {
        let path = root.join(dir);
        fs::create_dir_all(&path).unwrap();
        let mut pkg = json!({
            "name":name, "version":"1.0.0",
            "funding":[format!("https://example.invalid/{name}/first"),
                       {"type":"sponsor","url":format!("https://example.invalid/{name}/second")}]
        });
        if name == "app" {
            pkg["workspaces"] = json!(["packages/*"]);
            pkg["dependencies"] = json!({"demo":"1.0.0"});
        }
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    }
    cmd.current_dir(member.join("src")).env_clear();
    for key in [
        "PATH",
        "SystemRoot",
        "COMSPEC",
        "PATHEXT",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let result = cmd
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .env("npm_config_userconfig", tmp.path().join("user.npmrc"))
        .env("npm_config_globalconfig", tmp.path().join("global.npmrc"))
        .env("npm_config_registry", "http://127.0.0.1:1/")
        .env("npm_config_update_notifier", "false")
        .args(["fund", "--offline", "--browser=false", "--json"])
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success(), "{args:?} {result:?}");
    String::from_utf8(result.stdout).unwrap()
}

fn compare(args: &[&str], target: &str) {
    let actual = invoke(Command::new(env!("CARGO_BIN_EXE_mod")), args);
    let value: Value = serde_json::from_str(&actual).unwrap();
    assert_eq!(value["url"], format!("https://example.invalid/{target}"));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, invoke(npm, args), "{args:?}");
    }
}

#[test]
fn explicit_fund_name_uses_whole_inventory_and_project_config() {
    compare(&["demo"], "demo/second");
    compare(&["demo", "--which=1"], "demo/first");
}

#[test]
fn fund_directories_resolve_against_the_project_or_disabled_member_prefix() {
    compare(&["."], "app/second");
    compare(&["./other"], "other/second");
    compare(&["--no-workspaces", "."], "member/first");
}

#[test]
fn fund_uses_first_operand_and_parses_the_numeric_source_index() {
    compare(&["demo", "ignored", "--which=1.9"], "demo/first");
    compare(&["demo", "--which=0x2"], "demo/second");
}

#[test]
fn fund_source_index_uses_javascript_number_string_thresholds() {
    compare(&["demo", "--which=1e21"], "demo/first");
    compare(&["demo", "--which=2e-7"], "demo/second");
    let args = ["demo", "--which=1e20"];
    let actual = invoke(Command::new(env!("CARGO_BIN_EXE_mod")), &args);
    assert!(
        actual.starts_with("--which=100000000000000000000 is not a valid index\n"),
        "{actual}"
    );
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, invoke(npm, &args));
    }
}
