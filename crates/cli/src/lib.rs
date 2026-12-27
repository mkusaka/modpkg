//! Shared CLI rendering and diagnostic utilities.
#[path = "utils/audit_error.rs"]
pub mod audit_error;
#[path = "base_cmd/command.rs"]
pub mod base_cmd;
#[path = "utils/cli_only_flag.rs"]
pub mod cli_only_flag;
#[path = "utils/display.rs"]
pub mod display;
#[path = "cli/entry.rs"]
pub mod entry;
#[path = "utils/error_message.rs"]
pub mod error_message;
#[path = "utils/error_report.rs"]
pub mod error_report;
#[path = "utils/exit_handler/log_file.rs"]
pub mod log_file;
#[path = "cli/npm.rs"]
pub mod npm;
#[path = "cli/npx.rs"]
pub mod npx;
#[path = "utils/reify_finish.rs"]
pub mod reify_finish;
#[path = "utils/timers.rs"]
pub mod timers;

#[path = "utils/update_notifier.rs"]
pub mod update_notifier;
