//! Process-adapter state from lib/signals.js and lib/signal-handling.js.
//! The embedding event loop owns OS signal registration. Call dispatch
//! from a normal thread, never from an asynchronous signal handler.
use std::collections::BTreeMap;

/// Cooperative interruption points on the staging and publication paths.
/// Committed is reported after the old tree is no longer recoverable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReifyStep {
    Prepare,
    Stage,
    Plan,
    Extract,
    Link,
    Build,
    Committed,
}

type Check = dyn Fn(ReifyStep) -> Option<&'static str> + Send + Sync;

pub(crate) struct Checkpoint(Box<Check>);

impl std::fmt::Debug for Checkpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Checkpoint")
    }
}

impl crate::Arborist {
    /// The embedding application can forward pending signals from its
    /// event loop. Never run a Rust callback inside a POSIX signal handler.
    pub fn with_reify_checkpoint(
        mut self,
        poll: impl Fn(ReifyStep) -> Option<&'static str> + Send + Sync + 'static,
    ) -> Self {
        self.checkpoint = Some(Checkpoint(Box::new(poll)));
        self
    }

    pub(crate) fn interrupted(&self, step: ReifyStep) -> Result<(), crate::Error> {
        if let Some(signal) = self.checkpoint.as_ref().and_then(|hook| (hook.0)(step)) {
            return Err(crate::Error::new(signal, "process terminated"));
        }
        Ok(())
    }
}

pub fn signals(platform: &str) -> Vec<&'static str> {
    let mut result = vec!["SIGABRT", "SIGALRM", "SIGHUP", "SIGINT", "SIGTERM"];
    if platform != "win32" {
        result.extend([
            "SIGVTALRM",
            "SIGXCPU",
            "SIGXFSZ",
            "SIGUSR2",
            "SIGTRAP",
            "SIGSYS",
            "SIGQUIT",
            "SIGIOT",
        ]);
    }
    if platform == "linux" {
        result.extend(["SIGIO", "SIGPOLL", "SIGPWR", "SIGSTKFLT", "SIGUNUSED"]);
    }
    result
}

type Listener<'a> = Box<dyn FnOnce(&str) + Send + 'a>;

/// One subscription per reify operation. Finishing normally removes only
/// that operation. A signal drains the current group in insertion order.
#[derive(Default)]
pub struct SignalHandling<'a> {
    listeners: BTreeMap<usize, Listener<'a>>,
    next: usize,
    pending: Option<&'static str>,
}

impl<'a> SignalHandling<'a> {
    pub fn load(&mut self, callback: impl FnOnce(&str) + Send + 'a) -> usize {
        let key = self.next;
        self.next += 1;
        self.listeners.insert(key, Box::new(callback));
        key
    }

    pub fn unload(&mut self, key: usize) {
        self.listeners.remove(&key);
    }

    pub fn dispatch(&mut self, signal: &'static str, other_listeners: bool) {
        if self.listeners.is_empty() {
            return;
        }
        if !other_listeners {
            self.pending.get_or_insert(signal);
        }
        for callback in std::mem::take(&mut self.listeners).into_values() {
            callback(signal);
        }
    }

    /// After cleanup, re-deliver the original termination signal once.
    pub fn before_exit(&mut self, resend: impl FnOnce(&str)) {
        if let Some(saved) = self.pending.take() {
            resend(saved);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const WIN: &str = "SIGABRT SIGALRM SIGHUP SIGINT SIGTERM";
    const BSD: &str = "SIGVTALRM SIGXCPU SIGXFSZ SIGUSR2 SIGTRAP SIGSYS SIGQUIT SIGIOT";

    #[test]
    fn darwin() {
        assert_eq!(signals("darwin").join(" "), format!("{WIN} {BSD}"));
    }

    #[test]
    fn linux() {
        assert_eq!(
            signals("linux").join(" "),
            format!("{WIN} {BSD} SIGIO SIGPOLL SIGPWR SIGSTKFLT SIGUNUSED")
        );
    }

    #[test]
    fn win32() {
        assert_eq!(signals("win32").join(" "), WIN);
    }

    #[test]
    fn load_and_unload() {
        let mut events = SignalHandling::default();
        let id = events.load(|_| panic!());
        events.unload(id);
        for _ in 0..3 {
            events.dispatch("SIGINT", false);
            events.unload(id);
        }
        events.before_exit(|_| panic!());
        assert!(events.listeners.is_empty());
    }

    fn exercise(count: usize) {
        let seen = Mutex::new(Vec::new());
        let mut events = SignalHandling::default();
        for id in 0..count {
            let log = &seen;
            events.load(move |sig| {
                assert_eq!(sig, "SIGINT");
                log.lock().unwrap().push(id);
            });
        }
        events.dispatch("SIGINT", false);
        events.dispatch("SIGHUP", false);
        events.dispatch("SIGTERM", false);
        assert_eq!(*seen.lock().unwrap(), (0..count).collect::<Vec<_>>());
        let mut replay = None;
        events.before_exit(|sig| replay = Some(sig.to_owned()));
        assert_eq!(replay.as_deref(), Some("SIGINT"));
        events.before_exit(|_| panic!());
        assert!(events.listeners.is_empty());
        assert!(events.pending.is_none());
    }

    #[test]
    fn one_event() {
        exercise(1);
    }

    #[test]
    fn first_only() {
        exercise(1);
        let mut events = SignalHandling::default();
        events.load(|sig| assert_eq!(sig, "SIGINT"));
        events.dispatch("SIGINT", true);
        events.before_exit(|_| panic!());
    }

    #[test]
    fn two_handlers() {
        exercise(2);
    }

    #[test]
    fn cleanup() {
        let mut events = SignalHandling::default();
        for _ in 0..2 {
            events.load(|_| {});
        }
        events.dispatch("SIGINT", false);
        events.before_exit(|_| {});
        assert!(events.listeners.is_empty());
        assert!(events.pending.is_none());
    }

    #[test]
    fn no_listener_limit() {
        let mut events = SignalHandling::default();
        let keys: Vec<_> = (0..1000).map(|_| events.load(|_| panic!())).collect();
        for key in keys {
            events.unload(key);
        }
        assert!(events.listeners.is_empty());
    }
}
