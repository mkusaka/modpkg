//! npm/cli lib/commands/install-test.js and install-ci-test.js.
pub fn install_test(args: &[String], clean: bool) -> Result<i32, String> {
    let cfg = if clean {
        super::ci::ci_with_config(args)?
    } else {
        super::install::install_with_config("install", args)?
    };
    // Even in dry-run mode the explicit test runs. Only the pre/post
    // hooks are conditional, using the install's effective configuration.
    let ignore = cfg.get("ignore-scripts") == Some("true");
    let test = ["test".into(), format!("--ignore-scripts={ignore}")];
    super::run_script::run(&test, "test")
}
