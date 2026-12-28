//! Entry-to-exit handoff from npm/cli lib/cli/entry.js. The command owns
//! the update check. Startup does not create workers or make network requests.
use crate::update_notifier::Notification;
use std::sync::mpsc::Receiver;

#[path = "shim.rs"]
pub mod shim;

#[path = "session_exit.rs"]
mod session_exit;
pub use session_exit::{CommandFailure, SessionExit};

/// npm/cli lib/cli.js for an embedding Node host. Load configuration and
/// expose the sanitized diagnostics before handing the original invocation
/// to the caller. The binary keeps its own native startup path.
pub fn cli<R>(
    npm: &mut crate::npm::Npm,
    options: &std::collections::BTreeMap<String, String>,
    invocation: &[String],
    runtime: &mut impl crate::npm::Runtime,
    node: &str,
    entry: impl FnOnce(&mut crate::npm::Npm, &[String]) -> R,
) -> std::io::Result<R> {
    npm.load_with_runtime(options, invocation, runtime, |_, _| {})?;
    runtime.info(&format!("using npm@{}", npm.version));
    let version = node.strip_prefix('v').unwrap_or(node);
    if let Ok(version) = modpkg_node_semver::SemVer::parse(version) {
        runtime.info(&format!("using node@v{version}"));
    }
    Ok(entry(npm, invocation))
}

/// Preserve load/command errors verbatim. Notifications are best effort:
/// an unavailable result must never delay the command's exit.
pub fn finish<E, N, R>(
    result: Result<(), E>,
    pending: Option<Receiver<Option<N>>>,
    exit: impl FnOnce(Result<(), E>, Option<N>) -> R,
) -> R {
    let notification = pending.and_then(|rx| rx.try_recv().ok().flatten());
    exit(result, notification)
}

/// npm/cli lib/utils/error-message.js infers only a leading E[A-Z]+.
/// A subprocess may mention its own error code later in the message.
pub fn error_code(summary: &str) -> Option<&str> {
    let message = summary.strip_prefix("Error: ").unwrap_or(summary);
    let end = message
        .find(|c: char| !c.is_ascii_uppercase())
        .unwrap_or(message.len());
    (end > 1 && message.starts_with('E')).then(|| &message[..end])
}

/// Deliver a ready notification once before flushing either kind of host.
pub fn finish_with_notice<E>(
    result: Result<(), E>,
    pending: Option<Receiver<Option<Notification>>>,
    silent: bool,
    stderr: &mut impl std::io::Write,
) -> Result<(), E> {
    let checking = pending.is_some();
    finish(result, pending, |result, notification| {
        if let Some(notice) = notification {
            if silent {
                let _ = notice.deliver(&mut std::io::sink());
            } else {
                let _ = notice.deliver(stderr);
            }
        } else if checking {
            // Only the notice available before the drain can consume the throttle.
            let _ = stderr.flush();
        }
        result
    })
}
