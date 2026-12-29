//! npm/cli test/lib/commands/edit.js using a fixture editor and install hook.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn project(script: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"project","dependencies":{"semver":"1.0.0"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("testeditor.cjs"),
        r#"const fs=require("fs"),path=require("path");
const args=process.argv.slice(2);
args[args.length-1]=path.relative(fs.realpathSync(process.cwd()),fs.realpathSync(args.at(-1))).split(path.sep).join('/');
fs.writeFileSync("editor.json",JSON.stringify(args));
if(args[0]==="--fail") process.exit(1)"#,
    )
    .unwrap();
    for name in ["semver/node_modules/abbrev", "@npmcli/scoped-package"] {
        fs::create_dir_all(root.join("node_modules").join(name)).unwrap();
    }
    fs::write(
        root.join("node_modules/semver/package.json"),
        json!({"name":"semver","version":"1.0.0","scripts":{"install":script}}).to_string(),
    )
    .unwrap();
    tmp
}
fn invoke(root: &Path, args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_editor", "node testeditor.cjs")
        .args(["edit", "--dangerously-allow-all-scripts"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?} {out:?}");
    String::from_utf8(if ok { out.stdout } else { out.stderr }).unwrap()
}
fn editor(root: &Path) -> Value {
    serde_json::from_slice(&fs::read(root.join("editor.json")).unwrap()).unwrap()
}
#[test]
fn edit_rebuilds_selected_directory() {
    let d = project("echo installed > installed");
    let root = d.path();
    assert!(invoke(root, &["semver"], true).contains("rebuilt dependencies successfully"));
    assert_eq!(editor(root), json!(["node_modules/semver"]));
    assert!(root.join("node_modules/semver/installed").is_file());
}
#[test]
fn flags_before_directory() {
    let d = project("echo installed > installed");
    let root = d.path();
    invoke(
        root,
        &["semver", "--editor", "node testeditor.cjs --flag"],
        true,
    );
    assert_eq!(editor(root), json!(["--flag", "node_modules/semver"]));
    assert!(root.join("node_modules/semver/installed").is_file());
}
#[test]
fn install_failed() {
    let d = project("exit 1");
    assert!(invoke(d.path(), &["semver"], false).contains("command failed"));
    assert_eq!(editor(d.path()), json!(["node_modules/semver"]));
}
#[test]
fn editor_failed() {
    let d = project("echo ran > installed");
    assert!(
        invoke(
            d.path(),
            &["semver", "--editor=node testeditor.cjs --fail"],
            false
        )
        .contains("editor process exited with code: 1")
    );
    assert!(!d.path().join("node_modules/semver/installed").exists());
}
#[test]
fn usage() {
    let d = project("exit 1");
    assert!(invoke(d.path(), &[], false).contains("EUSAGE"));
    assert!(invoke(d.path(), &["abbrev"], false).contains("lstat"));
    assert!(!d.path().join("editor.json").exists());
}
#[test]
fn scoped_and_nested_packages() {
    let d = project("exit 1");
    for (name, expected) in [
        (
            "@npmcli/scoped-package",
            "node_modules/@npmcli/scoped-package",
        ),
        ("semver/abbrev", "node_modules/semver/node_modules/abbrev"),
    ] {
        invoke(d.path(), &[name], true);
        assert_eq!(editor(d.path()), json!([expected]));
    }
}
#[test]
fn edit_does_not_opt_in_scripts_by_default() {
    let d = project("echo ran > installed");
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(d.path())
        .env("HOME", d.path())
        .env("USERPROFILE", d.path())
        .args(["edit", "semver", "--editor=node testeditor.cjs"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(!d.path().join("node_modules/semver/installed").exists());
}
#[test]
fn shallow_completion() {
    let d = tempfile::tempdir().unwrap();
    for name in ["foo/node_modules/nested", "bar"] {
        fs::create_dir_all(d.path().join("node_modules").join(name)).unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(d.path())
        .env("HOME", d.path())
        .env_remove("NPM_CONFIG_PREFIX")
        .env("npm_config_prefix", d.path().join("global"))
        .env_remove("PREFIX")
        .env("COMP_CWORD", "2")
        .env("COMP_LINE", "mod edit ")
        .env("COMP_POINT", "9")
        .args(["completion", "--", "mod", "edit", ""])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["bar", "foo"]
    );
}
