//! Measure retained verified archive bytes at the extraction handoff. This is
//! not a process RSS estimate: it excludes HTTP, decompression and OS buffers.
use modpkg_arborist::{Arborist, ReifyOptions};
use modpkg_cacache::VerifiedContent;
use modpkg_pacote::extracted::extract_verified;
use modpkg_ssri::{Integrity, from_data};
use serde_json::json;
use std::{
    fs,
    sync::{Condvar, Mutex},
    time::Duration,
};

const LIMIT: usize = 4 * 1024 * 1024;

#[test]
fn simultaneous_verified_snapshots_spill_above_four_mib() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let archive = include_bytes!("../../pacote/tests/fixtures/abbrev-1.1.1.tgz");
    // Pad a valid gzip member with zeroes, including the padding in each SRI.
    let mut bytes = archive.to_vec();
    bytes.resize(LIMIT + 1, 0);
    let mut pkg = json!({"name":"root","version":"1.0.0","dependencies":{}});
    let mut packages = json!({});
    for (alias, len) in [("memory", LIMIT), ("disk", LIMIT + 1)] {
        let pin = from_data(&bytes[..len], "sha512").unwrap().to_string();
        pkg["dependencies"][alias] = json!("npm:abbrev@1.1.1");
        packages[format!("node_modules/{alias}")] = json!({
            "name":"abbrev","version":"1.1.1","integrity":pin,
            "resolved":format!("https://registry.npmjs.org/abbrev/-/{alias}.tgz")
        });
    }
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    packages[""] = pkg;
    let lock = json!({"lockfileVersion":3,"packages":packages});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let options = ReifyOptions {
        ignore_scripts: true,
        ..Default::default()
    };
    let ready = Condvar::new();
    let held = Mutex::new(Vec::new());
    Arborist::new(root)
        .reify_parallel(None, options, 2, |node, dest| {
            let pin = node.package["integrity"].as_str().unwrap();
            let key = Integrity::parse(pin).unwrap();
            let size = LIMIT + usize::from(node.location == "node_modules/disk");
            let data = VerifiedContent::from_reader(&bytes[..size], &key, None).unwrap();
            let resident = data.as_slice().map_or(0, <[u8]>::len);
            let spilled = data.size() - resident as u64;
            // Neither worker can start unpacking until both verified snapshots
            // are live. Bound the wait only to fail on a scheduling regression.
            let mut samples = held.lock().unwrap();
            samples.push((resident, spilled));
            ready.notify_all();
            let (samples, _) = ready
                .wait_timeout_while(samples, Duration::from_secs(15), |s| s.len() < 2)
                .unwrap();
            assert_eq!(samples.len(), 2);
            drop(samples);
            extract_verified(data, pin, dest, None).unwrap();
            Ok(())
        })
        .unwrap();

    let mut samples = held.into_inner().unwrap();
    samples.sort_unstable();
    assert_eq!(samples, [(0, LIMIT as u64 + 1), (LIMIT, 0)]);
    let modules = root.join("node_modules");
    let memory = fs::read(modules.join("memory/abbrev.js")).unwrap();
    assert!(!memory.is_empty());
    assert_eq!(memory, fs::read(modules.join("disk/abbrev.js")).unwrap());
    println!(
        "verified_buffers workers=2 resident_bytes={LIMIT} spooled_bytes={}",
        LIMIT + 1
    );
}
