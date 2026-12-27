//! Scoped observers for Arborist operations on the calling thread.
use std::{
    borrow::Cow,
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

/// Finishes an observed operation on drop, including on early error returns.
#[must_use]
pub struct Span {
    name: Cow<'static, str>,
    start: Instant,
    listener: Listener,
}

/// The CLI prepares workspace edits before handing an updated manifest to
/// Arborist. Use the same timer as the native disk request entry point.
pub fn start_user_requests() -> Option<Span> {
    start("idealTree:userRequests")
}

/// The innermost invocation owns its spans. Skip the clock when timing is off.
pub(crate) fn start(name: &'static str) -> Option<Span> {
    let listener = LISTENERS.with(|stack| stack.borrow().last().cloned())?;
    Some(Span {
        name: Cow::Borrowed(name),
        start: Instant::now(),
        listener,
    })
}

/// A phase split across several workspaces. Count only the measured
/// intervals, but report one completion to npm's per-name timer map.
pub(crate) struct Batch {
    listener: Option<Listener>,
    name: &'static str,
    elapsed: Duration,
}

impl Batch {
    pub(crate) fn new(name: &'static str) -> Self {
        Self {
            listener: LISTENERS.with(|stack| stack.borrow().last().cloned()),
            name,
            elapsed: Duration::ZERO,
        }
    }

    pub(crate) fn measure<T>(&mut self, action: impl FnOnce() -> T) -> T {
        if self.listener.is_none() {
            return action();
        }
        let start = Instant::now();
        let result = action();
        self.elapsed += start.elapsed();
        result
    }
}

impl Drop for Batch {
    fn drop(&mut self) {
        if let Some(listener) = &self.listener {
            listener(self.name, self.elapsed);
        }
    }
}

/// Delay formatting node paths until there is an active listener.
pub(crate) fn start_node(phase: &'static str, location: &str) -> Option<Span> {
    let mut span = start(phase)?;
    let label = if location.is_empty() {
        "#root"
    } else {
        location
    };
    span.name = Cow::Owned(format!("{phase}:{label}"));
    Some(span)
}

/// The listener stays on the caller thread. Pool workers record only
/// durations, which are delivered to this observer in job order.
pub(crate) fn extraction_reporter() -> Option<impl Fn(&str, Duration)> {
    let listener = LISTENERS.with(|stack| stack.borrow().last().cloned())?;
    Some(move |location: &str, elapsed| listener(&format!("reifyNode:{location}"), elapsed))
}

impl Drop for Span {
    fn drop(&mut self) {
        (self.listener)(&self.name, self.start.elapsed());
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
