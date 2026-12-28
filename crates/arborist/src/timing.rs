//! Scoped observers for Arborist operations on the calling thread.
use std::{
    borrow::Cow,
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

/// Boundaries of a named operation, corresponding to npm's time events.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Start,
    End(Duration),
}

type Listener = Rc<dyn Fn(&str, Event)>;

thread_local! {
    static LISTENERS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
}

/// Unregisters the listener on drop, including when dispatch returns early.
#[must_use]
pub struct Guard(Listener);

pub fn listen(callback: impl Fn(&str, Duration) + 'static) -> Guard {
    listen_events(move |name, event| {
        if let Event::End(duration) = event {
            callback(name, duration);
        }
    })
}

/// Observe both boundaries. Parallel extractions begin at dispatch and
/// report their worker durations on the calling thread in dispatch order.
pub fn listen_events(callback: impl Fn(&str, Event) + 'static) -> Guard {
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
    listener: Option<Listener>,
}

impl Span {
    fn begin(listener: Listener, name: Cow<'static, str>) -> Self {
        listener(&name, Event::Start);
        Self {
            name,
            start: Instant::now(),
            listener: Some(listener),
        }
    }

    pub(crate) fn finish(mut self, duration: Duration) {
        if let Some(listener) = self.listener.take() {
            listener(&self.name, Event::End(duration));
        }
    }
}

/// The CLI prepares workspace edits before handing an updated manifest to
/// Arborist. Use the same timer as the native disk request entry point.
pub fn start_user_requests() -> Option<Span> {
    start("idealTree:userRequests")
}

/// Loading an install's input snapshot and building the ideal tree happen
/// in the CLI. Frozen installs load their input directly in Arborist.
pub fn start_load_trees() -> Option<Span> {
    start("reify:loadTrees")
}

/// A dry-run compares inventories without entering the installer.
pub fn start_diff_trees() -> Option<Span> {
    start("reify:diffTrees")
}

/// The innermost invocation owns its spans. Skip the clock when timing is off.
pub(crate) fn start(name: &'static str) -> Option<Span> {
    let listener = LISTENERS.with(|stack| stack.borrow().last().cloned())?;
    Some(Span::begin(listener, Cow::Borrowed(name)))
}

/// A phase split across several operations. Count only the measured
/// intervals, but report one completion to npm's per-name timer map.
pub struct Batch {
    listener: Option<Listener>,
    name: &'static str,
    elapsed: Duration,
}

impl Batch {
    /// Public project files are staged before extraction and published
    /// afterwards. Neither extraction nor hidden-lock writes are save time.
    pub fn save() -> Self {
        Self::new("reify:save")
    }

    /// Stop this interval on any exit, including an early I/O failure.
    pub fn interval(&mut self) -> impl Drop + '_ {
        struct Interval<'a> {
            start: Option<Instant>,
            elapsed: &'a mut Duration,
        }

        impl Drop for Interval<'_> {
            fn drop(&mut self) {
                if let Some(start) = self.start {
                    *self.elapsed += start.elapsed();
                }
            }
        }

        Interval {
            start: self.listener.as_ref().map(|_| Instant::now()),
            elapsed: &mut self.elapsed,
        }
    }

    pub(crate) fn new(name: &'static str) -> Self {
        let listener = LISTENERS.with(|stack| stack.borrow().last().cloned());
        if let Some(notify) = &listener {
            notify(name, Event::Start);
        }
        Self {
            listener,
            name,
            elapsed: Duration::ZERO,
        }
    }

    pub(crate) fn measure<T>(&mut self, action: impl FnOnce() -> T) -> T {
        let _interval = self.interval();
        action()
    }
}

impl Drop for Batch {
    fn drop(&mut self) {
        if let Some(listener) = &self.listener {
            listener(self.name, Event::End(self.elapsed));
        }
    }
}

/// Delay formatting node paths until there is an active listener.
pub(crate) fn start_node(phase: &'static str, location: &str) -> Option<Span> {
    let listener = LISTENERS.with(|stack| stack.borrow().last().cloned())?;
    let label = if location.is_empty() {
        "#root"
    } else {
        location
    };
    let name = Cow::Owned(format!("{phase}:{label}"));
    Some(Span::begin(listener, name))
}

/// The listener stays on the caller thread. Pool workers record only
/// durations, which are delivered to this observer in job order.
pub(crate) fn extraction_spans<'a>(locations: impl Iterator<Item = &'a str>) -> Option<Vec<Span>> {
    let listener = LISTENERS.with(|stack| stack.borrow().last().cloned())?;
    let spans = locations
        .map(|location| {
            let name = Cow::Owned(format!("reifyNode:{location}"));
            Span::begin(listener.clone(), name)
        })
        .collect();
    Some(spans)
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some(listener) = self.listener.take() {
            listener(&self.name, Event::End(self.start.elapsed()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn disabled_timers_do_not_enumerate_extractions_or_format_nodes() {
        assert!(start_node("idealTree", "").is_none());
        let locations = std::iter::once("").inspect(|_| panic!("unexpected dispatch"));
        assert!(extraction_spans(locations).is_none());
        assert!(Batch::save().listener.is_none());
    }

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
