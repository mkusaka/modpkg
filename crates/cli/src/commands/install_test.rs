//! npm/cli lib/commands/install-test.js and install-ci-test.js.
pub fn install_test(args: &[String], clean: bool) -> Result<i32, String> {
    if clean {
        super::ci::ci(args)?;
    } else {
        super::install::install("install", args)?;
    }
    let mut test = vec!["test".into()];
    if args.iter().any(|s| s == "--ignore-scripts") {
        test.push("--ignore-scripts".into());
    }
    super::run_script::run(&test, "test")
}
