//! Verify worker bounds at Arborist's extraction boundary with a real archive.
use modpkg_arborist::{Arborist, Error, ReifyOptions};
use serde_json::json;
use std::{
    fs,
    sync::{Condvar, Mutex},
    time::Duration,
};

const ARCHIVE: &[u8] = include_bytes!("../../pacote/tests/fixtures/abbrev-1.1.1.tgz");

fn project(collision: bool) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let hash = modpkg_ssri::from_data(ARCHIVE, "sha512").unwrap();
    let integrity = hash.to_string();
    let mut pkg = json!({"name":"root","version":"1.0.0","dependencies":{}});
    let mut packages = json!({});
    for i in 0..12 {
        let name = if collision && i == 11 {
            "Alias-0".to_owned()
        } else {
            format!("alias-{i}")
        };
        pkg["dependencies"][&name] = json!("npm:abbrev@1.1.1");
        packages[format!("node_modules/{name}")] = json!({
            "name":"abbrev","version":"1.1.1","integrity":integrity,
            "resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz"
        });
    }
    fs::write(tmp.path().join("package.json"), pkg.to_string()).unwrap();
    packages[""] = pkg;
    let lock = json!({"lockfileVersion":3,"packages":packages});
    fs::write(tmp.path().join("package-lock.json"), lock.to_string()).unwrap();
    tmp
}

fn options() -> ReifyOptions<'static> {
    ReifyOptions {
        ignore_scripts: true,
        ..Default::default()
    }
}

#[test]
fn case_collisions_are_rejected_before_any_worker_can_write() {
    let tmp = project(true);
    let modules = tmp.path().join("node_modules");
    fs::create_dir(&modules).unwrap();
    let old = modules.join("original");
    fs::write(&old, "previous").unwrap();
    let error = Arborist::new(tmp.path())
        .reify_parallel(None, options(), 16, |_, _| panic!("unexpected extraction"))
        .unwrap_err();
    assert_eq!(error.code, "EINVALIDLOCATION");
    assert_eq!(fs::read_to_string(old).unwrap(), "previous");
}

#[test]
fn worker_limits_preserve_archive_contents_and_hidden_lock() {
    let mut reference = None;
    for limit in [1, 2, 4] {
        let tmp = project(false);
        let root = tmp.path();
        let original = fs::read(root.join("package-lock.json")).unwrap();
        let gate = Condvar::new();
        let active = Mutex::new((0, false));
        Arborist::new(root)
            .reify_parallel(None, options(), limit, |_, dest| {
                // Hold the first wave until all requested workers are present.
                // The timeout only prevents hangs when concurrency regresses.
                let mut state = active.lock().unwrap();
                state.0 += 1;
                assert!(state.0 <= limit);
                if state.0 == limit {
                    state.1 = true;
                    gate.notify_all();
                }
                let (state, _) = gate
                    .wait_timeout_while(state, Duration::from_secs(10), |state| !state.1)
                    .unwrap();
                if !state.1 {
                    return Err(Error::new("EIO", "worker queue failed to fill"));
                }
                drop(state);
                modpkg_pacote::extract(ARCHIVE, dest).unwrap();
                active.lock().unwrap().0 -= 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(active.into_inner().unwrap(), (0, true));
        assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), original);
        let modules = root.join("node_modules");
        let lock = fs::read(modules.join(".package-lock.json")).unwrap();
        let mut files = vec![lock];
        for i in 0..12 {
            let pkg = modules.join(format!("alias-{i}"));
            files.push(fs::read(pkg.join("package.json")).unwrap());
            files.push(fs::read(pkg.join("abbrev.js")).unwrap());
        }
        if let Some(expected) = &reference {
            assert_eq!(&files, expected);
        } else {
            reference = Some(files);
        }
    }
}

#[test]
fn empty_incremental_tree_reuses_modules_with_and_without_a_hidden_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"root","version":"1.0.0"});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let lock = json!({"lockfileVersion":3,"packages":{"":pkg}});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let modules = root.join("node_modules");
    fs::create_dir(&modules).unwrap();
    let marker = modules.join(".keep");
    fs::write(&marker, "unrelated").unwrap();
    let hidden = modules.join(".package-lock.json");
    let arb = Arborist::new(root);
    for limit in [1, 4] {
        let tree = arb.load_virtual().unwrap();
        let (_, unchanged) = arb
            .reify_parallel(Some(tree), options(), limit, |_, _| panic!("empty tree"))
            .unwrap();
        assert!(unchanged);
        assert_eq!(fs::read_to_string(&marker).unwrap(), "unrelated");
        assert!(hidden.is_file());
    }
}
