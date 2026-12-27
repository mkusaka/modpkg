//! Scoped forwarding for inherited Unix scripts, like lib/signal-manager.js.
//! Async handlers only increment lock-free counters. Each waiter owns its
//! child and forwards pending signals before it reaps the PID. No process
//! groups, global PID lists, or callbacks from signal context are needed.
use std::{
    io,
    process::{Command, ExitStatus},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

static INTERRUPTS: AtomicUsize = AtomicUsize::new(0);
static TERMINATIONS: AtomicUsize = AtomicUsize::new(0);
const SIGNALS: [(libc::c_int, &AtomicUsize); 2] =
    [(libc::SIGINT, &INTERRUPTS), (libc::SIGTERM, &TERMINATIONS)];

extern "C" fn notify(signal: libc::c_int) {
    match signal {
        libc::SIGINT => {
            INTERRUPTS.fetch_add(1, Ordering::Relaxed);
        }
        libc::SIGTERM => {
            TERMINATIONS.fetch_add(1, Ordering::Relaxed);
        }
        _ => {}
    }
}

struct Listeners {
    count: usize,
    saved: [Option<libc::sigaction>; 2],
}
static LISTENERS: Mutex<Listeners> = Mutex::new(Listeners {
    count: 0,
    saved: [None, None],
});

fn current(signal: libc::c_int) -> io::Result<libc::sigaction> {
    let mut previous = std::mem::MaybeUninit::zeroed();
    // SAFETY: the output is initialized on a successful sigaction query.
    unsafe {
        if libc::sigaction(signal, std::ptr::null(), previous.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(previous.assume_init())
    }
}

fn set(signal: libc::c_int, action: &libc::sigaction) -> io::Result<()> {
    // SAFETY: action is either the saved OS disposition or a fully initialized
    // signal action whose function has static lifetime and the C ABI.
    if unsafe { libc::sigaction(signal, action, std::ptr::null_mut()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

impl Listeners {
    fn install(&mut self) -> io::Result<()> {
        for (i, (signal, _)) in SIGNALS.iter().copied().enumerate() {
            let prior = current(signal)?;
            // Respect handlers and ignored signals set by the embedding host.
            if prior.sa_sigaction != libc::SIG_DFL {
                continue;
            }
            // SAFETY: POSIX sigaction is a C structure. Initialize its mask
            // explicitly before passing it to sigaction.
            let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
            // SAFETY: sa_mask points to writable signal-set storage.
            if unsafe { libc::sigemptyset(&mut action.sa_mask) } != 0 {
                return Err(io::Error::last_os_error());
            }
            action.sa_sigaction = notify as *const () as libc::sighandler_t;
            action.sa_flags = libc::SA_RESTART;
            set(signal, &action)?;
            self.saved[i] = Some(prior);
        }
        Ok(())
    }
    fn restore(&mut self) {
        for (i, (signal, _)) in SIGNALS.iter().copied().enumerate() {
            if let Some(prior) = self.saved[i].take()
                && current(signal)
                    .is_ok_and(|a| a.sa_sigaction == notify as *const () as libc::sighandler_t)
            {
                let _ = set(signal, &prior);
            }
        }
    }
}

struct Subscription([usize; 2]);
impl Subscription {
    fn add() -> io::Result<Self> {
        let mut listeners = LISTENERS.lock().unwrap_or_else(|e| e.into_inner());
        let subscription = Self(SIGNALS.map(|(_, counter)| counter.load(Ordering::Relaxed)));
        if listeners.count == 0
            && let Err(e) = listeners.install()
        {
            listeners.restore();
            return Err(e);
        }
        listeners.count += 1;
        Ok(subscription)
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        let mut listeners = LISTENERS.lock().unwrap_or_else(|e| e.into_inner());
        listeners.count -= 1;
        if listeners.count == 0 {
            listeners.restore();
        }
    }
}

pub(super) fn status(command: &mut Command) -> io::Result<ExitStatus> {
    // A host-provided reaper or SA_NOCLDWAIT can release a PID before our
    // waiter observes its exit. Leave forwarding to that host in this case.
    let child_action = current(libc::SIGCHLD)?;
    if child_action.sa_sigaction != libc::SIG_DFL || child_action.sa_flags & libc::SA_NOCLDWAIT != 0
    {
        return command.status();
    }
    let mut subscription = Subscription::add()?;
    let mut child = command.spawn()?;
    let mut delay = 1;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        for (i, (signal, counter)) in SIGNALS.iter().copied().enumerate() {
            let seen = counter.load(Ordering::Relaxed);
            if subscription.0[i] != seen {
                subscription.0[i] = seen;
                let pid = child.id() as libc::pid_t;
                if pid > 0 {
                    // SAFETY: only the positive PID of this waiter's own
                    // still-unreaped child is targeted, never a process group.
                    unsafe {
                        libc::kill(pid, signal);
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(delay));
        delay = (delay * 2).min(10);
    }
}

pub(super) fn propagate(signal: i32) -> io::Result<()> {
    if !matches!(signal, libc::SIGINT | libc::SIGTERM) {
        return Ok(());
    }
    // A separate foreground waiter may still own our handler. Do not cause
    // another script's termination to be broadcast to those children.
    let listeners = LISTENERS.lock().unwrap_or_else(|e| e.into_inner());
    if listeners.count != 0 {
        return Ok(());
    }
    // SAFETY: raise targets only this thread. It is called outside handlers
    // and after the ordinary run path has released its subscription.
    if unsafe { libc::raise(signal) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
