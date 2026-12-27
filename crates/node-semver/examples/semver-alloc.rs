//! Single-threaded allocation probe. No production crate uses this allocator.
#[path = "support/predicate.rs"]
mod predicate;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

struct Counting;
#[global_allocator]
static ALLOCATOR: Counting = Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static REALLOCS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);

// SAFETY: All allocations and frees use System. Atomic counters never
// allocate, unwind or change the pointer or layout passed to System.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size(), Relaxed);
        // SAFETY: Forward the caller's unchanged valid allocation layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size(), Relaxed);
        // SAFETY: Preserve both the layout and the zero-fill contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        REALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(size, Relaxed);
        // SAFETY: System allocated ptr. Forward its layout and requested size.
        unsafe { System.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: All live allocations came from System with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn main() {
    predicate::compare(2, |sample, batch| {
        let before = (
            ALLOCS.load(Relaxed),
            REALLOCS.load(Relaxed),
            BYTES.load(Relaxed),
        );
        let matches = batch();
        let allocations = ALLOCS.load(Relaxed).wrapping_sub(before.0);
        let reallocations = REALLOCS.load(Relaxed).wrapping_sub(before.1);
        let bytes = BYTES.load(Relaxed).wrapping_sub(before.2);
        println!(
            r#"{{"case":"{}","method":"{}","round":{},"checks":{},"matches":{},"allocations":{},"reallocations":{},"requested_bytes":{}}}"#,
            sample.case,
            sample.method,
            sample.round,
            sample.checks,
            matches,
            allocations,
            reallocations,
            bytes
        );
        matches
    });
}
