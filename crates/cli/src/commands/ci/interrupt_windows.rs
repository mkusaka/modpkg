//! Console interruption during a Windows installation. The handler runs
//! on a system thread. Only the dispatch thread touches the transaction.
use std::{
    io,
    sync::atomic::{AtomicU32, Ordering},
};
use windows_sys::Win32::{
    Foundation::ERROR_INVALID_HANDLE,
    System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler},
};

const OFF: u32 = u32::MAX;
const ARMED: u32 = OFF - 1;
static STATE: AtomicU32 = AtomicU32::new(OFF);

fn record(state: &AtomicU32, event: u32) -> i32 {
    if !matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
        return 0;
    }
    match state.compare_exchange(ARMED, event, Ordering::SeqCst, Ordering::SeqCst) {
        Err(OFF) => 0,
        _ => 1,
    }
}

unsafe extern "system" fn console_handler(event: u32) -> i32 {
    record(&STATE, event)
}

pub(super) fn pending() -> Option<&'static str> {
    match STATE.load(Ordering::SeqCst) {
        CTRL_C_EVENT => Some("SIGINT"),
        CTRL_BREAK_EVENT => Some("SIGBREAK"),
        _ => None,
    }
}

pub(super) struct Guard(bool);

impl Guard {
    pub(super) fn install() -> io::Result<Self> {
        STATE
            .compare_exchange(OFF, ARMED, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| io::Error::other("reify handler already installed"))?;
        // SAFETY: The callback has a static lifetime and the console ABI.
        if unsafe { SetConsoleCtrlHandler(Some(console_handler), 1) } == 0 {
            let error = io::Error::last_os_error();
            STATE.store(OFF, Ordering::SeqCst);
            if error.raw_os_error() == Some(ERROR_INVALID_HANDLE as i32) {
                // Detached processes have no console to subscribe to.
                return Ok(Self(false));
            }
            return Err(error);
        }
        Ok(Self(true))
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if self.0 {
            STATE.store(OFF, Ordering::SeqCst);
            // SAFETY: Remove only the handler registered by this guard.
            unsafe { SetConsoleCtrlHandler(Some(console_handler), 0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Console::CTRL_CLOSE_EVENT;

    #[test]
    fn first_interrupt_wins_only_while_armed() {
        for first in [CTRL_C_EVENT, CTRL_BREAK_EVENT] {
            let state = AtomicU32::new(OFF);
            assert_eq!(record(&state, first), 0);
            state.store(ARMED, Ordering::SeqCst);
            assert_eq!(record(&state, CTRL_CLOSE_EVENT), 0);
            assert_eq!(record(&state, first), 1);
            assert_eq!(record(&state, CTRL_C_EVENT), 1);
            assert_eq!(state.load(Ordering::SeqCst), first);
        }
    }

    #[test]
    fn registration_is_scoped_without_broadcasting_to_the_runner() {
        for _ in 0..2 {
            let guard = Guard::install().unwrap();
            assert_eq!(pending(), None);
            if guard.0 {
                assert_eq!(record(&STATE, CTRL_C_EVENT), 1);
                assert_eq!(pending(), Some("SIGINT"));
            }
            drop(guard);
            assert_eq!(pending(), None);
        }
    }
}
