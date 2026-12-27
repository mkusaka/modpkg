//! Synthetic ordered projections using npm/map-workspaces 5efc5e303d8837f23921813f2f2810ce36e0f1e4.
//! Both oracles used these directories, each named n<index> in package.json.
//! The disk oracle used mapWorkspaces({ cwd, pkg }) and the lock oracle used
//! mapWorkspaces.virtual({ cwd, lockfile: { packages } }) with root first.
use modpkg_map_workspaces::{Workspaces, map_virtual, map_workspaces};
use serde_json::json;
use std::fs;

const KEYS: &[&str] = &[
    "packs",
    "packs/.hidden",
    "packs/.hidden/z",
    "packs/.cache/leaf",
    "packs/a",
    "packs/a/leaf",
    "packs/b",
    "packs/b/leaf",
    "packs/b/.cache/leaf",
    "packs/b/.mid",
    "packs/b/.mid/tail",
    "packs/c/leaf",
    "packs/node_modules/foo",
    "apps/site",
    "apps/site/leaf",
    "services/lib",
];

fn paths(result: Workspaces, cwd: &std::path::Path) -> Vec<String> {
    result
        .into_iter()
        .map(|(name, path)| {
            let key = if name == "root" {
                ""
            } else {
                KEYS[name.strip_prefix('n').unwrap().parse::<usize>().unwrap()]
            };
            assert_eq!(path, cwd.join(key));
            name
        })
        .collect()
}

#[test]
fn nested_patterns_exclusions_and_directory_order() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path();
    let mut lock = json!({"packages": {"": {}}});
    for (index, key) in KEYS.iter().enumerate() {
        let path = cwd.join(key);
        fs::create_dir_all(&path).unwrap();
        let member = json!({"name": format!("n{index}")});
        fs::write(path.join("package.json"), member.to_string()).unwrap();
        lock["packages"][*key] = member;
    }
    // Each row lists workspace globs, disk matches and lock matches.
    let rows: serde_json::Value = serde_json::from_str(include_str!("nested.json")).unwrap();
    for row in rows.as_array().unwrap() {
        let root = json!({"name": "root", "workspaces": row[0]});
        fs::write(cwd.join("package.json"), root.to_string()).unwrap();
        lock["packages"][""] = root.clone();
        let disk = paths(map_workspaces(&root, cwd, &[]).unwrap(), cwd);
        let from_lock = paths(map_virtual(&lock, cwd).unwrap(), cwd);
        assert_eq!(json!(disk), row[1], "disk: {}", row[0]);
        assert_eq!(json!(from_lock), row[2], "lock: {}", row[0]);
    }
}
