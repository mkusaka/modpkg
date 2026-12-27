//! Entry-to-exit handoff from npm/cli lib/cli/entry.js. The command owns
//! the update check. Startup does not create workers or make network requests.
use crate::update_notifier::Notification;
use std::sync::mpsc::Receiver;

#[path = "session_exit.rs"]
mod session_exit;
pub use session_exit::{CommandFailure, SessionExit};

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

pub fn error_code(summary: &str) -> Option<&str> {
    summary
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .find(|word| {
            word.starts_with('E')
                && word.len() > 1
                && word
                    .bytes()
                    .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == b'_')
        })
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
