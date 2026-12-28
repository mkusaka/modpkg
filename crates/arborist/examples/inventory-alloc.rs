//! Single-threaded allocation probe. No production crate uses this allocator.
use modpkg_arborist::{Arborist, Inventory, Node, Shrinkwrap};
use serde_json::json;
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
static FREED: AtomicUsize = AtomicUsize::new(0);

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
        FREED.fetch_add(layout.size(), Relaxed);
        // SAFETY: System allocated ptr. Forward its layout and requested size.
        unsafe { System.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        FREED.fetch_add(layout.size(), Relaxed);
        // SAFETY: All live allocations came from System with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}

// The input nodes or lock already exist at the first snapshot. The retained
// delta includes any input storage released during the operation, but not
// allocator overhead. Report only after taking the second snapshot.
fn measure<T>(case: &str, nodes: usize, distinct: usize, run: impl FnOnce() -> T) -> T {
    let counters = [&ALLOCS, &REALLOCS, &BYTES, &FREED];
    let before = counters.map(|counter| counter.load(Relaxed));
    let output = run();
    let after = counters.map(|counter| counter.load(Relaxed));
    let requested = after[2] - before[2];
    let released = after[3] - before[3];
    let report = json!({
        "case": case, "nodes": nodes, "distinct_names": distinct,
        "allocations": after[0] - before[0], "reallocations": after[1] - before[1],
        "requested_bytes": requested, "retained_bytes": requested as i64 - released as i64
    });
    println!("{report}");
    output
}

fn secondary_indexes(distinct: usize) {
    const COUNT: usize = 10_000;
    let mut nodes: Vec<_> = (0..COUNT)
        .map(|i| {
            let group = i / distinct;
            let name = format!("pkg-{}", i % distinct);
            let location = format!("node_modules/group-{group}/node_modules/{name}");
            let mut pkg = json!({"version":"1.0.0","license":"MIT"});
            if i % 10 == 0 {
                pkg["name"] = json!("alias-target");
            }
            if i % 5 == 0 {
                pkg["funding"] = json!("https://example.invalid/fund");
            }
            Node::new(&location, pkg).unwrap()
        })
        .collect();
    let inventory = measure("inventory", COUNT, distinct, || {
        let mut inventory = Inventory::default();
        // Preserve the source Vec allocation across both snapshots.
        for node in nodes.drain(..) {
            inventory.add(node);
        }
        inventory
    });
    assert_eq!(inventory.iter().len(), COUNT);
    assert_eq!(inventory.values("name").count(), distinct);
    let aliases = inventory.query("packageName", Some("alias-target"));
    assert_eq!(aliases.count(), COUNT / 10);
    let funded = inventory.query("funding", Some("https://example.invalid/fund"));
    assert_eq!(funded.count(), COUNT / 5);
}

fn virtual_tree() {
    const COUNT: usize = 2_000;
    let mut packages = json!({"":{"name":"root","version":"1.0.0","dependencies":{}}});
    for i in 0..COUNT {
        let name = format!("pkg-{i}");
        packages[""]["dependencies"][&name] = json!("1.0.0");
        packages[format!("node_modules/{name}")] = json!({"version":"1.0.0"});
    }
    let raw = json!({"lockfileVersion":3,"packages":packages});
    let lock = Shrinkwrap::from_json(raw).unwrap();
    let tree = measure("load_virtual", COUNT + 1, COUNT + 1, || {
        Arborist::load_from_shrinkwrap(lock, None).unwrap()
    });
    assert_eq!(tree.inventory.iter().len(), COUNT + 1);
    assert!(tree.inventory.get("node_modules/pkg-1999").is_some());
}

fn main() {
    secondary_indexes(10_000);
    secondary_indexes(1_000);
    virtual_tree();
}
