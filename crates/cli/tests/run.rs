use std::{fs, process::Command};
#[test]
fn pre_main_post_and_forwarding() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("package.json"),r#"{"scripts":{"pretest":"node step.js","test":"node step.js","posttest":"node step.js","fail":"node -e \"process.exit(17)\""}} "#).unwrap();
    fs::write(
        dir.path().join("step.js"),
        r#"console.log(process.env.npm_lifecycle_event, JSON.stringify(process.argv.slice(2)))"#,
    )
    .unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args(args)
            .output()
            .unwrap()
    };
    let result = invoke(&["test", "--silent", "--", "--json", "one two"]);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        String::from_utf8(result.stdout)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["pretest []", "test [\"--json\",\"one two\"]", "posttest []"]
    );
    assert_eq!(invoke(&["run", "fail"]).status.code(), Some(17));
    assert!(invoke(&["run", "missing", "--if-present"]).status.success());
    assert!(!invoke(&["run", "missing"]).status.success());
}
