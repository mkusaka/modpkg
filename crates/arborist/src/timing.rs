//! Scoped observers for Arborist operations on the calling thread.
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

type Listener = Rc<dyn Fn(&str, Duration)>;

thread_local! {
    static LISTENERS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
}

/// Unregisters the listener on drop, including when dispatch returns early.
#[must_use]
pub struct Guard(Listener);

pub fn listen(callback: impl Fn(&str, Duration) + 'static) -> Guard {
    let listener: Listener = Rc::new(callback);
    LISTENERS.with(|stack| stack.borrow_mut().push(listener.clone()));
    Guard(listener)
}

impl Drop for Guard {
    fn drop(&mut self) {
        LISTENERS.with(|stack| stack.borrow_mut().retain(|f| !Rc::ptr_eq(&self.0, f)));
    }
}

pub(crate) struct Span {
    name: &'static str,
    start: Instant,
    listener: Listener,
}

/// The innermost invocation owns its spans. Skip the clock when timing is off.
pub(crate) fn start(name: &'static str) -> Option<Span> {
    let listener = LISTENERS.with(|stack| stack.borrow().last().cloned())?;
    Some(Span {
        name,
        start: Instant::now(),
        listener,
    })
}

impl Drop for Span {
    fn drop(&mut self) {
        (self.listener)(self.name, self.start.elapsed());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn listeners_are_scoped_to_invocations_and_threads() {
        assert!(start("disabled").is_none());
        let count = Rc::new(Cell::new(0));
        let saved = count.clone();
        let outer = listen(move |name, _| {
            assert_eq!(name, "outer");
            saved.set(saved.get() + 1);
        });
        drop(start("outer"));
        let inner = listen(|name, _| assert_eq!(name, "inner"));
        std::thread::spawn(|| assert!(start("isolated").is_none()))
            .join()
            .unwrap();
        drop(start("inner"));
        drop(outer);
        drop(start("inner"));
        drop(inner);
        assert_eq!(count.get(), 1);
        assert!(start("disabled").is_none());
    }
}
