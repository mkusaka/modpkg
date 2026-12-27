//! Entry-to-exit handoff from npm/cli lib/cli/entry.js. The command owns
//! the update check. Startup does not create workers or make network requests.
use std::sync::mpsc::Receiver;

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
