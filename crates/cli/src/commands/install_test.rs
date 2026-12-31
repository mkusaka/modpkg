//! npm/cli lib/commands/install-test.js and install-ci-test.js.
use crate::utils::exit_handler::ExitHandler;

pub fn install_test(args: &[String], clean: bool, exit: &mut ExitHandler) -> Result<i32, String> {
    if !clean && crate::utils::cmd_list::global_requested(args) {
        let (cfg, prefix) = super::global::run_with_config("install-test", args, exit)?;
        let local = match prefix {
            Some(path) => path,
            None => super::prefix::local_prefix()?,
        };
        let selection = super::workspaces::Selection {
            args: Vec::new(),
            workspace_prefix: None,
            targets: vec![(None, local)],
        };
        return super::run_script::run_selected(
            &[],
            "install-test",
            selection,
            &["test".into()],
            cfg,
            None,
        );
    }
    // Both install paths can change cwd to the workspace root. Capture
    // implicit member selection before that change, but only run on success.
    let args = if clean {
        super::ci::clean_options(args)
    } else {
        args
    };
    // A missing explicit prefix leaves cwd at the caller. Keep both
    // phases on that prefix, even if the install creates it.
    let missing = if clean {
        crate::utils::cmd_list::missing_project_prefix()
    } else {
        crate::utils::cmd_list::missing_install_prefix()
    };
    let selection = if let Some(path) = missing {
        super::workspaces::select_at(args, false, path.to_owned(), path)?
    } else {
        super::workspaces::select_for_scripts(args)?
    };
    let command = if clean {
        "install-ci-test"
    } else {
        "install-test"
    };
    let history = super::run_script::NoticeHistory::default();
    let cfg = if clean {
        super::ci::ci_with_config(args, command, Some(&history), exit)?
    } else {
        super::install::install_with_config(command, args, Some(&history), Some(exit))?
    };
    super::run_script::run_selected(
        args,
        command,
        selection,
        &["test".into()],
        cfg,
        Some(history),
    )
}
