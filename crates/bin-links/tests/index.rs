//! npm/bin-links test/index.js and test/link-bins.js.
use modpkg_bin_links::{BinLinks, LinkRequest, Platform};
use serde_json::{Value, json};
use std::path::Path;

#[test]
fn dispatch() {
    // index.json contains both package paths for every upstream TAP snapshot.
    let rows: Vec<Value> = serde_json::from_str(include_str!("index.json")).unwrap();
    assert_eq!(rows.len(), 32);
    let pkg = json!({"bin":{"foo":"bar"},"man":["foo.1.gz"]});
    for row in rows {
        let path = Path::new(row["path"].as_str().unwrap());
        let global = row["global"].as_bool().unwrap();
        let top = row["top"].as_bool().unwrap();
        let force = row["force"].as_bool().unwrap();
        let result = LinkRequest::new(path, &pkg, top, global, force);
        let forwarded = result.map(|request| {
            json!({
                "path":request.path,
                "pkg":request.pkg,
                "top":request.top,
                "force":request.force
            })
        });
        assert_eq!(json!(forwarded), row["expected"], "{row}");
    }
}

#[test]
fn link_bins() {
    let pkg = json!({"name":"foo","bin":"foo.js"});
    let path = Path::new("/path/to/lib/node_modules/foo");
    let request = LinkRequest::new(path, &pkg, true, true, false).unwrap();
    for platform in [Platform::Windows, Platform::Posix] {
        let mut plans = request.link_bins(platform).unwrap();
        let plan = plans.next().unwrap();
        assert!(plans.next().is_none());
        assert_eq!(plan.source, path.join("foo.js"));
        let expected = match platform {
            Platform::Windows => r"SHIM node_modules\foo\foo.js \path\to\lib\foo",
            Platform::Posix => "LINK ../lib/node_modules/foo/foo.js /path/to/bin/foo",
        };
        let separator = if platform.is_windows() { "\\" } else { "/" };
        let render = |p: &Path| p.to_str().unwrap().replace(['/', '\\'], separator);
        let kind = match plan.files.len() {
            1 => "LINK",
            3 => "SHIM",
            count => panic!("unexpected destination count {count}"),
        };
        let from = render(&plan.from);
        let to = render(&plan.to);
        assert_eq!(format!("{kind} {from} {to}"), expected);
    }
}

#[test]
fn no_bins_to_link() {
    let pkg = json!({"name":"foo"});
    let path = Path::new("/path/to/node_modules/foo");
    let request = LinkRequest::new(path, &pkg, true, true, false).unwrap();
    for platform in [Platform::Windows, Platform::Posix] {
        assert!(request.link_bins(platform).unwrap().next().is_none());
    }
}

#[test]
fn global_link_matches_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("lib/node_modules/@foo/bar");
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(path.join("foo.js"), "#!/usr/bin/env node\n").unwrap();
    let pkg = json!({"name":"@foo/bar","bin":"foo.js","man":["foo.1.gz"]});
    let request = LinkRequest::new(&path, &pkg, true, true, false).unwrap();
    let mut plans = request.link_bins(Platform::native()).unwrap();
    let plan = plans.next().unwrap();
    let files = BinLinks::default()
        .link(&path, &pkg, true, true, false)
        .unwrap();
    assert_eq!(files, plan.files);
    assert!(files.iter().all(|p| p.is_file()));
    assert!(!tmp.path().join("share/man").exists());
    #[cfg(unix)]
    assert_eq!(std::fs::read_link(&plan.to).unwrap(), plan.from);
}
