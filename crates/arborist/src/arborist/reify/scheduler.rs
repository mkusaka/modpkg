//! Bounded sibling extraction. Only the worker budget adapts; result indexes,
//! validation batches and lifecycle ordering never depend on wall-clock time.
use crate::{Error, Node};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        OnceLock,
    },
    time::{Duration, Instant},
};

// reify.js #extractOrLink checks the destination before calling pacote.
// The sparse staging step already created the directory, so a missing or
// replaced entry is an error. Never follow a link while checking its type.
fn destination(path: &Path) -> Result<(), Error> {
    if !path.symlink_metadata().map_err(super::io_error)?.is_dir() {
        return Err(Error::new(
            "ENOTDIR",
            format!("not a directory, {}", path.display()),
        ));
    }
    Ok(())
}

pub(super) fn serial(
    jobs: &[(&Node, PathBuf)],
    mut extract: impl FnMut(&Node, &Path) -> Result<(), Error>,
) -> Vec<Result<(), Error>> {
    jobs.iter()
        .map(|(node, path)| {
            let _span = crate::timing::start_node("reifyNode", &node.location);
            destination(path)?;
            extract(node, path)
        })
        .collect()
}

pub(super) struct Scheduler {
    ceiling: usize,
    workers: usize,
}

impl Scheduler {
    const JOBS_PER_WORKER: usize = 8;

    pub(super) fn new(limit: usize) -> Self {
        let ceiling = limit.clamp(1, 16);
        Self {
            ceiling,
            workers: ceiling,
        }
    }

    pub(super) fn batch_size(&self) -> usize {
        if self.ceiling == 1 {
            1
        } else {
            self.ceiling * Self::JOBS_PER_WORKER
        }
    }

    /// Verification holds a private snapshot per worker. Respect the
    /// extraction ceiling and limit the resident snapshots to four.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn verification(batch_size: usize) -> Self {
        Self::new((batch_size / Self::JOBS_PER_WORKER).min(4))
    }

    fn observe(
        &mut self,
        jobs: usize,
        launching: Duration,
        total: Duration,
        limited_to: Option<usize>,
    ) {
        // A failed launch is direct evidence of resource pressure. A slow
        // batch with fewer workers must not trigger a larger launch request.
        if let Some(available) = limited_to {
            debug_assert!((1..self.workers).contains(&available));
            self.workers = available;
            return;
        }
        // After a failed first spawn, drain one batch on the caller before
        // trying a single sibling again. There is no launch time to measure.
        if self.workers == 1 && self.ceiling > 1 && jobs >= 2 {
            self.workers = 2;
            return;
        }
        // A short final batch or a narrow nested level doesn't measure
        // saturation. Learn from sustained queues only. The gap between
        // thresholds avoids oscillation when launch and useful work overlap.
        if jobs < 2 * self.workers || self.ceiling < 3 || launching.is_zero() {
            return;
        }
        if total <= launching.saturating_mul(2) {
            self.workers = self.workers.div_ceil(2).max(2);
        } else if total >= launching.saturating_mul(4) {
            self.workers = (self.workers * 2).min(self.ceiling);
        }
    }

    pub(super) fn run(
        &mut self,
        jobs: &[(&Node, PathBuf)],
        extract: &(impl Fn(&Node, &Path) -> Result<(), Error> + Sync),
    ) -> Vec<Result<(), Error>> {
        if jobs.len() <= 1 || self.ceiling == 1 {
            return serial(jobs, extract);
        }
        let locations = jobs.iter().map(|(node, _)| node.location.as_str());
        let report = crate::timing::extraction_spans(locations);
        let timings = report
            .as_ref()
            .map(|_| (0..jobs.len()).map(|_| OnceLock::new()).collect::<Vec<_>>());
        let next = AtomicUsize::new(0);
        let results: Vec<_> = (0..jobs.len()).map(|_| OnceLock::new()).collect();
        let run = || loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some((node, path)) = jobs.get(index) else {
                break;
            };
            let unpack = || destination(path).and_then(|()| extract(node, path));
            let result = if let Some(times) = &timings {
                let start = Instant::now();
                let result = unpack();
                let _ = times[index].set(start.elapsed());
                result
            } else {
                unpack()
            };
            let _ = results[index].set(result);
        };
        let started = Instant::now();
        let mut limited_to = None;
        let launching = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 1..self.workers.min(jobs.len()) {
                // The caller also drains the queue. Earlier workers may
                // have already processed most of a fast cache-hit batch.
                if next.load(Ordering::Relaxed) >= jobs.len() - 1 {
                    break;
                }
                let Ok(handle) = std::thread::Builder::new().spawn_scoped(scope, run) else {
                    limited_to = Some(handles.len() + 1);
                    break;
                };
                handles.push(handle);
            }
            let launching = started.elapsed();
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
            for handle in handles {
                let _ = handle.join();
            }
            launching
        });
        self.observe(jobs.len(), launching, started.elapsed(), limited_to);
        if let (Some(report), Some(times)) = (report, timings) {
            for (span, slot) in report.into_iter().zip(times) {
                if let Some(elapsed) = slot.into_inner() {
                    span.finish(elapsed);
                }
            }
        }
        results
            .into_iter()
            .map(|slot| {
                slot.into_inner()
                    .unwrap_or_else(|| Err(Error::new("EIO", "Extraction worker failed")))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn verification_never_exceeds_the_extraction_or_snapshot_budget() {
        for limit in 1..=16 {
            let batch_size = Scheduler::new(limit).batch_size();
            let verifier = Scheduler::verification(batch_size);
            assert_eq!(verifier.workers, limit.min(4));
            assert_eq!(verifier.ceiling, limit.min(4));
        }
    }

    fn stage(root: &Path, name: &str) -> PathBuf {
        let path = root.join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    // npm/cli workspaces/arborist/test/arborist/reify.js:2806.
    #[test]
    fn extraction_requires_a_real_directory() {
        let sandbox = tempfile::tempdir().unwrap();
        let root = sandbox.path();
        let node = Node::new("node_modules/example", serde_json::json!({})).unwrap();
        let file = root.join("file");
        std::fs::write(&file, "unchanged").unwrap();
        let dir = stage(root, "directory");
        let missing = root.join("missing");
        let jobs = [
            (&node, file.clone()),
            (&node, dir.clone()),
            (&node, missing),
        ];
        for limit in [1, 2] {
            let calls = AtomicUsize::new(0);
            let results = Scheduler::new(limit).run(&jobs, &|_, path| {
                assert_eq!(path, dir);
                calls.fetch_add(1, Ordering::Relaxed);
                Ok(())
            });
            let error = results[0].as_ref().unwrap_err();
            assert_eq!(error.code, "ENOTDIR");
            assert_eq!(
                error.message,
                format!("not a directory, {}", file.display())
            );
            assert!(results[1].is_ok());
            assert_eq!(results[2].as_ref().unwrap_err().code, "EIO");
            assert_eq!(calls.load(Ordering::Relaxed), 1);
        }
        assert_eq!(std::fs::read_to_string(file).unwrap(), "unchanged");
    }

    #[cfg(unix)]
    #[test]
    fn extraction_does_not_follow_a_directory_link() {
        let sandbox = tempfile::tempdir().unwrap();
        let target = stage(sandbox.path(), "target");
        let link = sandbox.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let node = Node::new("node_modules/example", serde_json::json!({})).unwrap();
        let results = serial(&[(&node, link)], |_, _| panic!("unexpected extraction"));
        assert_eq!(results[0].as_ref().unwrap_err().code, "ENOTDIR");
        assert_eq!(std::fs::read_dir(target).unwrap().count(), 0);
    }

    #[test]
    fn fast_and_slow_batches_adapt_within_the_requested_ceiling() {
        let mut scheduler = Scheduler::new(7);
        let ms = Duration::from_millis;
        for (jobs, total, expected) in [
            (2, 1, 7),
            (56, 2, 4),
            (56, 2, 2),
            (56, 1, 2),
            (56, 3, 2),
            (56, 4, 4),
            (56, 40, 7),
            (56, 40, 7),
        ] {
            scheduler.observe(jobs, ms(1), ms(total), None);
            assert_eq!(scheduler.workers, expected);
            assert_eq!(scheduler.batch_size(), 56);
        }
        assert_eq!(Scheduler::new(usize::MAX).batch_size(), 128);
        assert_eq!(Scheduler::new(0).batch_size(), 1);
    }

    #[test]
    fn launch_pressure_takes_priority_over_slow_batches_and_recovers() {
        let ms = Duration::from_millis;
        let node = Node::new("node_modules/example", serde_json::json!({})).unwrap();
        let sandbox = tempfile::tempdir().unwrap();
        let jobs: Vec<_> = (0..16)
            .map(|i| (&node, stage(sandbox.path(), &i.to_string())))
            .collect();
        for limit in [2, 7, 16] {
            let mut scheduler = Scheduler::new(limit);
            let window = scheduler.batch_size();
            if limit > 2 {
                scheduler.observe(window, ms(1), ms(100), Some(3));
                assert_eq!(scheduler.workers, 3);
            }
            scheduler.observe(window, ms(1), ms(100), Some(1));
            assert_eq!(scheduler.workers, 1);

            let owner = std::thread::current().id();
            let calls = AtomicUsize::new(0);
            let results = scheduler.run(&jobs, &|_, path| {
                assert_eq!(std::thread::current().id(), owner);
                let i = calls.fetch_add(1, Ordering::Relaxed);
                assert_eq!(path, jobs[i].1);
                Ok(())
            });
            assert_eq!(calls.load(Ordering::Relaxed), jobs.len());
            assert!(results.iter().all(Result::is_ok));
            assert_eq!(scheduler.workers, 2);

            // A narrow level cannot justify growth. Sustained work can.
            scheduler.observe(3, ms(1), ms(100), None);
            assert_eq!(scheduler.workers, 2);
            for expected in [4, 8, 16, 16] {
                scheduler.observe(window, ms(1), ms(100), None);
                assert_eq!(scheduler.workers, expected.min(limit));
                assert_eq!(scheduler.batch_size(), window);
            }
        }
    }

    #[test]
    fn serial_limit_never_spawns_or_reorders_extractions() {
        let node = Node::new("node_modules/example", serde_json::json!({})).unwrap();
        let sandbox = tempfile::tempdir().unwrap();
        let jobs: Vec<_> = (0..10)
            .map(|i| (&node, stage(sandbox.path(), &i.to_string())))
            .collect();
        let owner = std::thread::current().id();
        let expected = AtomicUsize::new(0);
        for result in Scheduler::new(1).run(&jobs, &|_, path| {
            assert_eq!(std::thread::current().id(), owner);
            let i = expected.fetch_add(1, Ordering::Relaxed);
            assert_eq!(path, jobs[i].1);
            Ok(())
        }) {
            result.unwrap();
        }
        assert_eq!(expected.load(Ordering::Relaxed), jobs.len());
    }

    #[test]
    fn parallel_timings_return_to_the_owner_in_job_order_including_errors() {
        let owner = std::thread::current().id();
        let (send, recv) = std::sync::mpsc::channel();
        use crate::timing::Event;
        let listener = crate::timing::listen_events(move |name, event| {
            assert_eq!(std::thread::current().id(), owner);
            send.send((name.to_owned(), event)).unwrap();
        });
        let nodes: Vec<_> = ["a", "b", "c", "d"]
            .into_iter()
            .map(|name| Node::new(&format!("node_modules/{name}"), serde_json::json!({})).unwrap())
            .collect();
        let sandbox = tempfile::tempdir().unwrap();
        let jobs: Vec<_> = nodes
            .iter()
            .map(|node| (node, stage(sandbox.path(), &node.location)))
            .collect();
        let results = Scheduler::new(3).run(&jobs, &|node, _| {
            if node.name == "c" {
                Err(Error::new("EFETCH", "c"))
            } else {
                Ok(())
            }
        });
        assert_eq!(results[2].as_ref().unwrap_err().code, "EFETCH");
        drop(listener);
        for node in &nodes {
            let (name, event) = recv.try_recv().unwrap();
            assert_eq!(name, format!("reifyNode:{}", node.location));
            assert_eq!(event, Event::Start);
        }
        let completed: Vec<_> = recv
            .try_iter()
            .map(|(name, event)| {
                assert!(matches!(event, Event::End(_)));
                name
            })
            .collect();
        assert_eq!(
            completed,
            [
                "reifyNode:node_modules/a",
                "reifyNode:node_modules/b",
                "reifyNode:node_modules/c",
                "reifyNode:node_modules/d",
            ]
        );
    }

    #[test]
    fn out_of_order_failures_are_returned_in_lock_order() {
        let node = Node::new("node_modules/example", serde_json::json!({})).unwrap();
        let sandbox = tempfile::tempdir().unwrap();
        let jobs: Vec<_> = (0..30)
            .map(|i| (&node, stage(sandbox.path(), &i.to_string())))
            .collect();
        let mut scheduler = Scheduler::new(3);
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let results = scheduler.run(&jobs, &|_, path| {
            peak.fetch_max(active.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            if path == jobs[0].1 {
                std::thread::sleep(Duration::from_millis(5));
            }
            active.fetch_sub(1, Ordering::SeqCst);
            let name = path.file_name().unwrap().to_str().unwrap();
            Err(Error::new("EFETCH", name))
        });
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert!(peak.load(Ordering::SeqCst) <= 3);
        assert_eq!(results.len(), jobs.len());
        for (i, result) in results.into_iter().enumerate() {
            assert_eq!(result.unwrap_err().message, i.to_string());
        }
    }
}
