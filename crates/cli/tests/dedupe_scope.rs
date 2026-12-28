//! npm/cli workspaces/arborist/lib/arborist/index.js dedupe gathers names
//! globally, while reify.js selects which installed packages may change.
#[path = "support/isolated_registry.rs"]
mod isolated_registry;
use isolated_registry::Registry;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn invoke(root: &Path, registry: &Registry, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .args(["--json", "--ignore-scripts", "--no-audit", "--no-fund"])
        .arg("--registry")
        .arg(&registry.url)
        .arg("--cache")
        .arg(root.join(".cache"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn lock(root: &Path, name: &str) -> Value {
    serde_json::from_slice(&fs::read(root.join(name)).unwrap()).unwrap()
}

const PUBLIC: &str = "package-lock.json";
const HIDDEN: &str = "node_modules/.package-lock.json";
const A: &str = "packages/a/node_modules/shared";
const B: &str = "packages/b/node_modules/shared";

fn fixture() -> (tempfile::TempDir, Registry) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let registry = Registry::start(
        &json!({"registry":[{"name":"shared","version":"1.0.0"}]}),
        false,
    );
    for (name, dir) in [("app", ""), ("a", "packages/a"), ("b", "packages/b")] {
        let mut pkg = json!({
            "name":name,"version":"1.0.0","dependencies":{"shared":"1.0.0"}
        });
        if dir.is_empty() {
            pkg["workspaces"] = json!(["packages/*"]);
        }
        fs::create_dir_all(root.join(dir)).unwrap();
        fs::write(root.join(dir).join("package.json"), pkg.to_string()).unwrap();
    }
    invoke(root, &registry, &["install"]);
    // Seed redundant copies with the real package bytes and pinned source.
    for location in [A, B] {
        let dest = root.join(location);
        fs::create_dir_all(&dest).unwrap();
        for file in ["package.json", "index.js", "bin.js"] {
            fs::copy(root.join("node_modules/shared").join(file), dest.join(file)).unwrap();
        }
    }
    for file in [PUBLIC, HIDDEN] {
        let mut data = lock(root, file);
        let meta = data["packages"]["node_modules/shared"].clone();
        for location in [A, B] {
            data["packages"][location] = meta.clone();
        }
        fs::write(root.join(file), data.to_string()).unwrap();
    }
    (temp, registry)
}

#[test]
fn selected_preview_and_find_dupes_do_not_mutate_the_tree() {
    let (temp, registry) = fixture();
    let root = temp.path();
    let public = fs::read(root.join(PUBLIC)).unwrap();
    let hidden = fs::read(root.join(HIDDEN)).unwrap();
    for (cwd, args, location) in [
        (
            root.to_owned(),
            vec!["dedupe", "--workspace=a", "--dry-run"],
            A,
        ),
        (root.to_owned(), vec!["find-dupes", "-w", "packages/b"], B),
        (
            root.join("packages/a"),
            vec!["find-dupes", "--no-dry-run"],
            A,
        ),
    ] {
        let diff = invoke(&cwd, &registry, &args);
        assert_eq!(diff["removed"], 1, "{diff}");
        assert_eq!(diff["remove"][0]["name"], "shared");
        let removed = Path::new(diff["remove"][0]["path"].as_str().unwrap());
        assert_eq!(
            removed.canonicalize().unwrap(),
            root.join(location).canonicalize().unwrap()
        );
    }
    assert_eq!(fs::read(root.join(PUBLIC)).unwrap(), public);
    assert_eq!(fs::read(root.join(HIDDEN)).unwrap(), hidden);
    for location in [A, B] {
        assert!(root.join(location).join("package.json").is_file());
    }
}

#[test]
fn workspace_dedupe_writes_the_ideal_lock_but_preserves_other_members_on_disk() {
    let (temp, registry) = fixture();
    let root = temp.path();
    let manifest = fs::read(root.join("packages/b/package.json")).unwrap();
    let sibling = fs::read(root.join(B).join("package.json")).unwrap();
    let diff = invoke(root, &registry, &["dedupe", "-w", "a"]);
    assert_eq!(diff["removed"], 1, "{diff}");
    assert!(!root.join(A).exists());
    assert_eq!(
        fs::read(root.join(B).join("package.json")).unwrap(),
        sibling
    );
    assert_eq!(
        fs::read(root.join("packages/b/package.json")).unwrap(),
        manifest
    );
    let hidden = lock(root, HIDDEN);
    assert!(hidden["packages"].get(A).is_none());
    assert_eq!(hidden["packages"][B]["version"], "1.0.0");
    let public = lock(root, PUBLIC);
    for location in [A, B] {
        assert!(public["packages"].get(location).is_none(), "{public}");
    }
}

#[test]
fn lock_only_reports_no_physical_removals() {
    let (temp, registry) = fixture();
    let root = temp.path();
    let hidden = fs::read(root.join(HIDDEN)).unwrap();
    let diff = invoke(
        root,
        &registry,
        &["dedupe", "--workspaces", "--package-lock-only"],
    );
    assert_eq!(diff["removed"], 0);
    assert_eq!(fs::read(root.join(HIDDEN)).unwrap(), hidden);
    let public = lock(root, PUBLIC);
    for location in [A, B] {
        assert!(public["packages"].get(location).is_none());
        assert!(root.join(location).join("package.json").is_file());
    }
}

#[test]
fn disabled_workspaces_keep_nested_copies_outside_the_physical_diff() {
    for disabled_in_project in [false, true] {
        let (temp, registry) = fixture();
        let root = temp.path();
        let config = format!("workspaces={}\n", !disabled_in_project);
        fs::write(root.join(".npmrc"), config).unwrap();
        let public = fs::read(root.join(PUBLIC)).unwrap();
        let hidden = fs::read(root.join(HIDDEN)).unwrap();
        let mut preview = vec!["find-dupes", "--no-dry-run"];
        let mut apply = vec!["dedupe"];
        if !disabled_in_project {
            preview.push("--no-workspaces");
            apply.push("--workspaces=false");
        }
        let diff = invoke(root, &registry, &preview);
        assert_eq!(diff["removed"], 0, "{diff}");
        let all = invoke(root, &registry, &["find-dupes", "--workspaces"]);
        assert_eq!(all["removed"], 2, "{all}");
        assert_eq!(fs::read(root.join(PUBLIC)).unwrap(), public);
        assert_eq!(fs::read(root.join(HIDDEN)).unwrap(), hidden);
        let diff = invoke(root, &registry, &apply);
        assert_eq!(diff["removed"], 0, "{diff}");
        for location in [A, B] {
            assert!(root.join(location).join("package.json").is_file());
            assert!(lock(root, PUBLIC)["packages"].get(location).is_none());
            assert_eq!(lock(root, HIDDEN)["packages"][location]["version"], "1.0.0");
        }
    }
}

#[test]
fn configured_dedupe_matches_named_preview_and_preserves_unselected_files() {
    let (temp, registry) = fixture();
    let root = temp.path();
    let explicit = invoke(root, &registry, &["find-dupes", "-w", "a"]);
    let sibling = invoke(root, &registry, &["find-dupes", "-w", "b"]);
    fs::write(root.join(".npmrc"), "workspace[]=a\n").unwrap();
    let configured = invoke(root, &registry, &["find-dupes"]);
    assert_eq!(configured["remove"], explicit["remove"]);
    assert_eq!(configured["removed"], 1);
    let override_b = invoke(root, &registry, &["find-dupes", "-w", "b"]);
    assert_eq!(override_b["remove"], sibling["remove"]);
    let diff = invoke(root, &registry, &["dedupe"]);
    assert_eq!(diff["removed"], 1);
    assert!(!root.join(A).exists());
    assert!(root.join(B).join("package.json").is_file());
    assert_eq!(lock(root, HIDDEN)["packages"][B]["version"], "1.0.0");
}
