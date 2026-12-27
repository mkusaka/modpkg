//! npm/cli test/lib/base-cmd.js and test/lib/lifecycle-cmd.js (ISC).
use modpkg_cli::base_cmd::Command;
use modpkg_config::definition::Definition;
use serde_json::json;

fn test_command() -> Command<'static> {
    Command::new("test-command", "Test command description")
}

fn option(key: &str, default: &str, description: &str) -> Definition {
    Definition::new(
        Some(key),
        json!({
            "type":"String", "default":default, "description":description,
            "usage":format!("--{key}=<{key}>")
        }),
    )
    .unwrap()
}

fn options(river_description: &str) -> String {
    let defs = [
        option("mountain", "everest", "Your favorite mountain"),
        option("river", "nile", river_description),
    ];
    let mut cmd = Command::new("test-command", "Test command description");
    cmd.params = &["mountain", "river"];
    cmd.definitions = Some(&defs);
    let global = option("mountain", "denali", "not the command definition");
    cmd.usage("npm", &[global], true)
}

#[test]
fn no_options() {
    let usage = test_command().usage("npm", &[], true);
    assert!(usage.contains("Test command description"));
    assert!(usage.contains("npm test-command"));
    assert!(!usage.contains("Options:"));
}

#[test]
fn local_definitions() {
    let usage = options("Your favorite river");
    assert!(usage.contains("Test command description"));
    assert!(usage.contains("Options:"));
    assert!(usage.contains("--mountain"));
    assert!(usage.contains("--river"));
    assert!(usage.contains("Your favorite river"));
    assert!(!usage.contains("not the command definition"));
}

#[test]
fn subcommands() {
    let children = [
        Command::new("with-desc", "Subcommand with description"),
        Command::new("no-desc", ""),
    ];
    let mut cmd = Command::new("test-command", "Test command description");
    cmd.subcommands = &children;
    let usage = cmd.usage("npm", &[], true);
    assert!(usage.contains("Subcommands:"));
    assert!(usage.contains("npm test-command with-desc"));
    assert!(usage.contains("  with-desc\n    Subcommand with description"));
    assert!(usage.contains("  no-desc\n\nRun"));
}

#[test]
fn empty_description() {
    let usage = options("");
    assert!(usage.contains("Options:"));
    assert!(usage.contains("--mountain"));
    assert!(usage.contains("Your favorite mountain"));
    assert!(usage.contains("[--river=<river>]"));
    assert!(!usage.contains("  --river"));
}

#[test]
fn base_execution() {
    let result = test_command().exec::<()>(&[], |_, _| panic!("unexpected dispatch"));
    assert_eq!(result, None);
}

#[test]
fn lifecycle() {
    let stage = Command::lifecycle("test-stage");
    assert!(stage.usage("npm", &[], true).contains("test-stage"));
    let args = ["some".to_owned(), "args".to_owned()];
    let run = |command: &str, forwarded: &[String]| {
        assert_eq!(command, "run");
        assert_eq!(forwarded, ["test-stage", "some", "args"]);
        "called the right thing"
    };
    assert_eq!(stage.exec(&args, run), Some("called the right thing"));
    assert_eq!(
        stage.exec_workspaces(&args, run),
        Some("called the right thing")
    );
    assert_eq!(args, ["some", "args"]);
}
