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

fn workspace_flags(leaves: usize, isolated: bool) {
    const MEMBERS: usize = 64;
    let manifest = json!({"name":"project","version":"1.0.0","workspaces":["packages/*"]});
    let mut packages = json!({"":manifest});
    for i in 0..MEMBERS {
        let name = format!("unit-{i}");
        let location = format!("packages/{name}");
        packages[&location] = json!({"name":name,"version":"1.0.0","dependencies":{}});
        packages[format!("node_modules/{name}")] = json!({"link":true,"resolved":location});
    }
    for i in 0..leaves {
        let name = format!("pkg-{i}");
        let parent = format!("packages/unit-{}", i % MEMBERS);
        packages[&parent]["dependencies"][&name] = json!("1.0.0");
        packages[format!("node_modules/{name}")] = json!({
            "version":"1.0.0","license":"MIT","engines":{"node":">=18"}
        });
    }
    let mut data = json!({"lockfileVersion":3});
    data["packages"] = packages;
    let lock = Shrinkwrap::from_json(data).unwrap();
    let nodes = 1 + leaves + MEMBERS * 2;
    let names = 1 + leaves + MEMBERS;
    let check = |label, flag_label, lock, manifest, members| {
        let tree = measure(label, nodes, names, || {
            Arborist::load_from_shrinkwrap(lock, Some(manifest)).unwrap()
        });
        assert_eq!(tree.inventory.iter().len(), nodes);
        assert_eq!(tree.root().unwrap().edges_out.len(), members);
        let suspect = measure(flag_label, nodes, names, || {
            tree.flags_suspect(true).unwrap()
        });
        assert_eq!(suspect, members != MEMBERS);
        for i in 0..MEMBERS {
            let name = format!("unit-{i}");
            let installed = format!("node_modules/{name}");
            let path = format!("packages/{name}");
            let link = tree.inventory.get(&installed).unwrap();
            assert_eq!(link.target.as_ref(), Some(&path));
            let edge = tree.root().unwrap().edges_out.get(&name);
            if i < members {
                assert_eq!(edge.unwrap().to.as_ref(), Some(&installed));
            } else {
                assert!(edge.is_none());
            }
        }
        for i in 0..leaves {
            let parent = format!("packages/unit-{}", i % MEMBERS);
            let node = tree.inventory.get(&parent).unwrap();
            let dep = format!("pkg-{i}");
            let path = format!("node_modules/{dep}");
            assert_eq!(node.edges_out[&dep].to.as_ref(), Some(&path));
        }
    };
    // One load, one flag check and no sibling lock copies in the RSS mode.
    if isolated {
        check("workspace_large", "flags_large", lock, manifest, MEMBERS);
        return;
    }
    check(
        "workspace_match",
        "flags_match",
        lock.clone(),
        manifest.clone(),
        MEMBERS,
    );
    let mut edited = manifest;
    edited["workspaces"] = json!(["packages/unit-0"]);
    check("workspace_edit", "flags_edit", lock, edited, 1);
}

fn frozen_trees() {
    use modpkg_arborist::ReifyOptions;
    use std::fs;

    const COUNT: usize = 512;
    let project = tempfile::tempdir().unwrap();
    let public = project.path().join("package-lock.json");
    let manifest = project.path().join("package.json");
    let pin = modpkg_ssri::from_data(b"frozen fixture", "sha512")
        .unwrap()
        .to_string();
    let mut data = json!({
        "lockfileVersion":3,
        "packages":{"":{"name":"project","version":"1.0.0","dependencies":{}}}
    });
    for i in 0..COUNT {
        let name = format!("frozen-{i}");
        data["packages"][""]["dependencies"][&name] = json!("1.0.0");
        data["packages"][format!("node_modules/{name}")] = json!({
            "version":"1.0.0",
            "resolved":format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz"),
            "integrity":pin,
            "license":"MIT"
        });
    }
    let bytes = serde_json::to_vec(&data).unwrap();
    fs::write(&public, &bytes).unwrap();
    let arb = Arborist::new(project.path());
    for edited in [false, true] {
        let mut root = data["packages"][""].clone();
        if edited {
            root["dependencies"]
                .as_object_mut()
                .unwrap()
                .shift_remove("frozen-0");
        }
        fs::write(&manifest, serde_json::to_vec(&root).unwrap()).unwrap();
        let count = COUNT + 1 - usize::from(edited);
        let load = |case, strict_allow_scripts| {
            let tree = measure(case, count, count, || {
                arb.frozen_tree_with_options(ReifyOptions {
                    strict_allow_scripts,
                    ..Default::default()
                })
                .unwrap()
            });
            assert_eq!(tree.inventory.iter().len(), count);
            assert_eq!(tree.root().unwrap().edges_out.len(), count - 1);
            assert_eq!(
                tree.inventory.get("node_modules/frozen-0").is_none(),
                edited
            );
            let lock = tree.hidden_lockfile().unwrap();
            for i in usize::from(edited)..COUNT {
                let path = format!("node_modules/frozen-{i}");
                assert_eq!(lock["packages"][&path], data["packages"][&path]);
            }
            serde_json::to_vec(&lock).unwrap()
        };
        let (ordinary, strict) = if edited {
            ("frozen_edit", "strict_edit")
        } else {
            ("frozen_match", "strict_match")
        };
        assert_eq!(load(ordinary, false), load(strict, true));
        assert_eq!(fs::read(&public).unwrap(), bytes);
    }
}

fn project_tables() {
    const COUNT: usize = 2_000;
    let integrity = modpkg_ssri::from_data(b"synthetic archive", "sha512")
        .unwrap()
        .to_string();
    let mut data = json!({
        "name":"projection", "version":"1.0.0", "lockfileVersion":3, "requires":true,
        "packages":{"":{"name":"projection","version":"1.0.0","dependencies":{}}}
    });
    for i in 0..COUNT {
        let name = format!("pkg-{i:04}");
        data["packages"][""]["dependencies"][&name] = json!("1.0.0");
        data["packages"][format!("node_modules/{name}")] = json!({
            "version":"1.0.0",
            "resolved":format!("https://registry.example/{name}/-/{name}-1.0.0.tgz"),
            "integrity":integrity,
            "engines":{"node":">=18"},
            "license":"MIT"
        });
    }
    let lock = Shrinkwrap::from_json(data.clone()).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let public = measure("project_public", COUNT + 1, COUNT + 1, || {
        tree.lockfile_v3().unwrap()
    });
    assert_eq!(
        serde_json::to_vec(&public).unwrap(),
        serde_json::to_vec(&data).unwrap()
    );
    data["packages"].as_object_mut().unwrap().shift_remove("");
    let hidden = measure("project_hidden", COUNT, COUNT, || {
        tree.hidden_lockfile().unwrap()
    });
    assert_eq!(
        serde_json::to_vec(&hidden).unwrap(),
        serde_json::to_vec(&data).unwrap()
    );
}

// Compare two production render paths with the same prepared document.
// Snapshot comparison consumes its candidate, so count requests without
// attributing deallocation of the input to the renderer.
fn render_cost<T>(version: u64, changed: bool, path: &str, run: impl FnOnce() -> T) -> T {
    let before = [&ALLOCS, &REALLOCS, &BYTES].map(|n| n.load(Relaxed));
    let output = run();
    let allocations = ALLOCS.load(Relaxed) - before[0];
    let reallocations = REALLOCS.load(Relaxed) - before[1];
    let requested = BYTES.load(Relaxed) - before[2];
    let report = json!({
        "case":"render", "version":version, "changed":changed, "path":path,
        "allocations":allocations, "reallocations":reallocations, "requested_bytes":requested
    });
    println!("{report}");
    output
}

fn lockfile(version: u64) {
    const COUNT: usize = 1_000;
    let tmp = tempfile::tempdir().unwrap();
    let mut data = json!({
        "name":"root", "version":"1.0.0", "lockfileVersion":version,
        "packages":{"":{"name":"root","version":"1.0.0","dependencies":{}}}
    });
    for i in (0..COUNT).rev() {
        let name = format!("pkg-{i}");
        data["packages"][""]["dependencies"][&name] = json!("1.0.0");
        let record = json!({"version":"1.0.0"});
        data["packages"][format!("node_modules/{name}")] = record.clone();
        if version == 2 {
            data["dependencies"][&name] = record;
        }
    }
    let input = format!("\u{feff}{data:#}\n").replace('\n', "\r\n");
    let bytes = input.as_bytes();
    let arb = Arborist::new(tmp.path());
    let case = format!("parse_v{version}");
    let payload = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap();
    let parse = || serde_json::from_slice::<serde_json::Value>(payload).unwrap();
    let mut candidate = measure(&case, COUNT + 1, COUNT + 1, parse);
    assert_eq!(candidate, data);
    let (_, reference) = arb.load_install_snapshot(bytes).unwrap();
    for changed in [false, true] {
        if changed {
            candidate["packages"]["node_modules/pkg-1"]["version"] = json!("1.0.1");
            if version == 2 {
                candidate["dependencies"]["pkg-1"]["version"] = json!("1.0.1");
            }
        }
        let generic = render_cost(version, changed, "generic", || {
            Shrinkwrap::render(&candidate, bytes).unwrap()
        });
        let prepared = candidate.clone();
        let saved = render_cost(version, changed, "snapshot", || {
            reference.render_if_changed(prepared).unwrap()
        });
        assert_eq!(saved.is_some(), changed);
        assert_eq!(saved.as_deref().unwrap_or(&input), generic);
        assert!(generic.starts_with("\u{feff}{\r\n"));
        let rendered = generic.strip_prefix('\u{feff}').unwrap();
        let parsed: serde_json::Value = serde_json::from_str(rendered).unwrap();
        assert_eq!(parsed, candidate);
        if changed {
            let keys = parsed["packages"].as_object().unwrap().keys();
            assert!(keys.is_sorted());
            let sorted = render_cost(version, changed, "snapshot-sorted", || {
                reference.render_if_changed(parsed).unwrap()
            });
            assert_eq!(sorted.as_deref(), Some(generic.as_str()));
        }
    }
}

// PERF-015: time only the membership probes on an already validated flat
// tree. Compare the original two forward lookups and reverse scan with
// one forward lookup. Parsing, provenance checks and filesystem calls are
// deliberately excluded. Both variants use the same maps and hash seeds.
fn hidden_membership(inventory: &Inventory, lock: &Shrinkwrap) {
    use std::{hint::black_box, time::Instant};

    let count = lock.packages.len();
    assert_eq!(inventory.iter().len(), count + 1);
    let sample = |reverse: bool| {
        let start = Instant::now();
        for _ in 0..32 {
            let mut matched = 0;
            for (loc, _) in inventory.iter() {
                if loc.is_empty() {
                    continue;
                }
                if reverse {
                    assert!(lock.packages.contains_key(black_box(loc)));
                }
                black_box(lock.packages.get(black_box(loc)).unwrap());
                matched += 1;
            }
            assert_eq!(matched, count);
            if reverse {
                for loc in lock.packages.keys() {
                    black_box(inventory.get(black_box(loc.as_str())).unwrap());
                }
            }
        }
        start.elapsed().as_nanos()
    };
    sample(true);
    sample(false);
    let mut before = [0; 8];
    let mut after = [0; 8];
    for i in 0..before.len() {
        if i % 2 == 0 {
            before[i] = sample(true);
            after[i] = sample(false);
        } else {
            after[i] = sample(false);
            before[i] = sample(true);
        }
    }
    let report = json!({
        "case": "hidden_membership", "packages": count, "passes_per_sample": 32,
        "original_ns": before, "single_lookup_ns": after
    });
    println!("{report}");
}

fn actual_tree(hidden: bool) {
    use std::fs;

    const COUNT: usize = 1_000;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut packages = json!({"":{"name":"root","version":"1.0.0"}});
    fs::write(root.join("package.json"), packages[""].to_string()).unwrap();
    let digest = |bytes: &[u8]| {
        let hash = modpkg_ssri::from_data(bytes, "sha512").unwrap();
        hash.to_string()
    };
    let original = digest(b"original");
    for i in 0..COUNT {
        let name = format!("pkg-{i}");
        let location = format!("node_modules/{name}");
        let dir = root.join(&location);
        fs::create_dir_all(&dir).unwrap();
        let manifest = json!({"name":name,"version":"1.0.0"});
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
        packages[location] = json!({
            "version":"1.0.0", "integrity":original,
            "resolved":format!("https://example.invalid/{name}.tgz")
        });
    }
    let lock = json!({"lockfileVersion":3,"packages":packages});
    let bytes = serde_json::to_vec(&lock).unwrap();
    let path = root.join("package-lock.json");
    fs::write(&path, &bytes).unwrap();
    let arb = Arborist::new(root);
    let (_, reference) = arb.load_install_snapshot(&bytes).unwrap();
    let check = |case: &str, reuse: bool, expected: &serde_json::Value| {
        let tree = measure(case, COUNT + 1, COUNT + 1, || {
            let snapshot = reuse.then_some(&reference);
            arb.load_actual_with_reference(snapshot).unwrap()
        });
        assert_eq!(tree.inventory.iter().len(), COUNT + 1);
        for i in 0..COUNT {
            let location = format!("node_modules/pkg-{i}");
            let node = tree.inventory.get(&location).unwrap();
            let record = &expected["packages"][&location];
            for field in ["version", "resolved", "integrity"] {
                assert_eq!(node.package[field], record[field]);
            }
        }
    };

    if hidden {
        // Reuse npm's existing hidden cache. The public lock must lose to a
        // valid hidden record, but must win again after invalidation.
        let mut snapshot = lock.clone();
        snapshot["packages"]
            .as_object_mut()
            .unwrap()
            .shift_remove("");
        snapshot["packages"]["node_modules/pkg-0"]["integrity"] = json!(digest(b"hidden"));
        let cache = root.join("node_modules/.package-lock.json");
        let data = serde_json::to_vec(&snapshot).unwrap();
        fs::write(&cache, &data).unwrap();
        check("actual_hidden", true, &snapshot);
        let actual = arb.load_actual().unwrap();
        let loaded = measure("hidden_validation", COUNT + 1, COUNT + 1, || {
            Shrinkwrap::load_hidden(root, &actual).unwrap()
        });
        assert_eq!(&loaded.packages, snapshot["packages"].as_object().unwrap());
        hidden_membership(&actual.inventory, &loaded);
        fs::File::options()
            .write(true)
            .open(&cache)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000))
            .unwrap();
        assert_eq!(
            Shrinkwrap::load_hidden(root, &actual).unwrap_err().code,
            "ESTALE"
        );
        check("actual_hidden_stale", true, &lock);
        assert_eq!(fs::read(&cache).unwrap(), data);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        return;
    }

    // No hidden lock. The reference may save a parse but cannot replace
    // validation of the public file after an equal-length edit.
    check("actual_fresh", false, &lock);
    check("actual_reuse", true, &lock);
    for (case, index) in [("actual_stale", 1), ("actual_late_stale", COUNT - 1)] {
        let mut edited = lock.clone();
        let package = &mut edited["packages"][format!("node_modules/pkg-{index}")];
        let suffix = "x".repeat(index.to_string().len());
        package["resolved"] = json!(format!("https://example.invalid/pkg-{suffix}.tgz"));
        package["integrity"] = json!(digest(b"modified"));
        let changed = serde_json::to_vec(&edited).unwrap();
        assert_eq!(changed.len(), bytes.len());
        if index == COUNT - 1 {
            let prefix = bytes.len() * 9 / 10;
            assert_eq!(changed[..prefix], bytes[..prefix]);
        }
        fs::write(&path, &changed).unwrap();
        check(case, true, &edited);
        assert_eq!(fs::read(&path).unwrap(), changed);
    }
}

fn reload_hoisted_edges() {
    const COUNT: usize = 1_000;
    const PROVIDER: &str = "node_modules/provider";
    let mut packages = json!({
        "":{"name":"root","version":"1.0.0","dependencies":{}},
        "node_modules/provider":{"version":"1.0.0"}
    });
    for i in 0..COUNT {
        let name = format!("group-{i}");
        packages[""]["dependencies"][&name] = json!("1.0.0");
        packages[format!("node_modules/{name}")] = json!({
            "version":"1.0.0", "dependencies":{"leaf":"1.0.0"}
        });
        packages[format!("node_modules/{name}/node_modules/leaf")] = json!({
            "version":"1.0.0", "dependencies":{"provider":"1.0.0"},
            "optionalDependencies":{"absent":"1.0.0"}
        });
    }
    let raw = json!({"lockfileVersion":3,"packages":packages});
    let lock = Shrinkwrap::from_json(raw).unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let nodes = COUNT * 2 + 2;
    assert_eq!(tree.inventory.iter().len(), nodes);
    // Count only the production refresh after the first resolution.
    measure("reload_hoisted", nodes, COUNT + 3, || {
        tree.reload_edges().unwrap();
    });
    let incoming = &tree.inventory.get(PROVIDER).unwrap().edges_in;
    assert_eq!(incoming.len(), COUNT);
    for (i, (location, name)) in incoming.iter().enumerate() {
        let group = format!("node_modules/group-{i}");
        let leaf = format!("{group}/node_modules/leaf");
        assert_eq!(location, &leaf);
        assert_eq!(name, "provider");
        let parent = tree.inventory.get(&group).unwrap();
        assert_eq!(parent.edges_out["leaf"].to.as_ref(), Some(&leaf));
        let node = tree.inventory.get(location).unwrap();
        assert_eq!(node.edges_out["provider"].to.as_deref(), Some(PROVIDER));
        assert!(node.edges_out["absent"].to.is_none());
    }
}

// Pack and validate separately to count only the production extraction
// path. Each archive contains the same payloads and number of leaves.
fn extraction_paths() {
    use modpkg_pacote::{dir::Options, DirFetcher};
    use std::fs;

    const COUNT: usize = 1_024;
    let archive = |nested: bool| {
        let source = tempfile::tempdir().unwrap();
        let root = source.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"paths","version":"1.0.0"}"#,
        )
        .unwrap();
        let mut files = vec!["package.json".to_owned()];
        for index in 0..COUNT {
            let leaf = format!("file-{index:04}.js");
            let name = if nested {
                format!(
                    "lib/group-{:02}/generated/client/feature/types/{leaf}",
                    index % 64
                )
            } else {
                leaf
            };
            let path = root.join(&name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, index.to_le_bytes()).unwrap();
            files.push(name);
        }
        let list = |_: &std::path::Path, _: &serde_json::Value, _: Option<&std::path::Path>| {
            Ok(files.clone())
        };
        let options = Options {
            ignore_scripts: true,
            packlist: Some(&list),
            ..Options::default()
        };
        let bytes = DirFetcher::open(root, "file:.", options)
            .unwrap()
            .tarball()
            .unwrap();
        (bytes, files)
    };
    let fixtures = [
        ("extract_flat", archive(false)),
        ("extract_nested", archive(true)),
    ];
    for round in 0..=4 {
        for offset in 0..2 {
            let (case, (bytes, files)) = &fixtures[(round + offset) % 2];
            let dest = tempfile::tempdir().unwrap();
            let run = || modpkg_pacote::extract(bytes, dest.path()).unwrap();
            if round == 0 {
                run();
            } else {
                measure(case, files.len(), files.len(), run);
            }
            // Build the verified snapshot outside the comparison interval.
            // Its storage is released when matches_verified consumes it.
            let hash = modpkg_ssri::from_data(bytes, "sha512").unwrap();
            let pin = modpkg_ssri::Integrity::parse(&hash.to_string()).unwrap();
            let content = modpkg_pacote::extracted::VerifiedContent::from_reader(
                bytes.as_slice(),
                &pin,
                Some(bytes.len() as u64),
            )
            .unwrap();
            let compare =
                || modpkg_pacote::extracted::matches_verified(content, dest.path()).unwrap();
            if round == 0 {
                assert!(compare());
            } else {
                let label = case.replace("extract", "compare");
                assert!(measure(&label, files.len(), files.len(), compare));
            }
            assert_eq!(
                fs::read_to_string(dest.path().join("package.json")).unwrap(),
                r#"{"name":"paths","version":"1.0.0"}"#
            );
            for (index, name) in files.iter().skip(1).enumerate() {
                assert_eq!(
                    fs::read(dest.path().join(name)).unwrap(),
                    index.to_le_bytes()
                );
            }
        }
    }
}

// Isolate the location comparisons used for unchanged hoisted dependencies.
// Populate names and locations outside both allocation intervals.
fn retained_locations() {
    const COUNT: usize = 10_000;
    let pairs: Vec<_> = (0..COUNT)
        .map(|i| {
            let scope = if i % 2 == 0 { "@scope/" } else { "" };
            let name = format!("{scope}package-{i}");
            let prefix = if i % 4 < 2 {
                ""
            } else {
                "node_modules/parent/"
            };
            let location = format!("{prefix}node_modules/{name}");
            (name, location)
        })
        .collect();
    let matches = |cmp: fn(&str, &str) -> bool| {
        pairs
            .iter()
            .filter(|(name, location)| cmp(name, location))
            .count()
    };
    let formatted = measure("formatted-location", COUNT, COUNT, || {
        matches(|name, location| location == format!("node_modules/{name}"))
    });
    let borrowed = measure("borrowed-location", COUNT, COUNT, || {
        matches(|name, location| location.strip_prefix("node_modules/") == Some(name))
    });
    assert_eq!(formatted, COUNT / 2);
    assert_eq!(borrowed, formatted);
}

// Compare dense and sparse flag walks over the same installed inventory.
// Setup and every-node semantic checks are outside the allocation window.
fn flag_walk() {
    use modpkg_arborist::Flags;
    const COUNT: usize = 1000;
    for (case, reachable) in [("flags_dense", COUNT), ("flags_sparse", 1)] {
        let mut packages = json!({"": {"name":"project", "version":"1.0.0", "dependencies":{}}});
        for i in 0..COUNT {
            let name = format!("pkg-{i}");
            packages[format!("node_modules/{name}")] = json!({"version":"1.0.0"});
            if i < reachable {
                packages[""]["dependencies"][&name] = json!("1.0.0");
            }
        }
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let flags = measure(case, COUNT + 1, COUNT + 1, || {
            tree.calc_dep_flags(Flags::default())
        });
        assert_eq!(flags.len(), COUNT + 1);
        assert_eq!(flags[""], Flags::default());
        for i in 0..COUNT {
            let f = flags[format!("node_modules/pkg-{i}").as_str()];
            let absent = i >= reachable;
            assert_eq!(
                (f.dev, f.optional, f.dev_optional, f.extraneous, f.peer),
                (absent, absent, absent, absent, absent)
            );
        }
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--walk-flags") {
        flag_walk();
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--retained-locations") {
        retained_locations();
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--render") {
        lockfile(2);
        lockfile(3);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--hidden") {
        actual_tree(true);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--actual") {
        actual_tree(false);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--extract") {
        extraction_paths();
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--workspace-rss") {
        workspace_flags(10_000, true);
        return;
    }
    secondary_indexes(10_000);
    secondary_indexes(1_000);
    virtual_tree();
    project_tables();
    workspace_flags(2_000, false);
    frozen_trees();
    lockfile(2);
    lockfile(3);
    actual_tree(false);
    reload_hoisted_edges();
}
