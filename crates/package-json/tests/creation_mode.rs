//! Node's default creation mode applies only to a new package.json.
#![cfg(unix)]

use modpkg_package_json::PackageJson;
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

#[test]
fn new_manifest_uses_process_umask_without_changing_existing_permissions() {
    const CHILD: &str = "MODPKG_CREATION_MODE_CHILD";
    if let Some(dir) = std::env::var_os(CHILD) {
        let dir = Path::new(&dir);
        let mode = |name| fs::metadata(dir.join(name)).unwrap().permissions().mode() & 0o777;
        // A same-process create is the control, including any applicable ACL.
        fs::write(dir.join("regular-control"), "control").unwrap();
        let mut manifest = PackageJson::create(dir);
        manifest.content = json!({"name":"ordinary"});
        manifest.save_for_init(false).unwrap();
        assert_eq!(mode("package.json"), mode("regular-control"));
        fs::set_permissions(dir.join("package.json"), fs::Permissions::from_mode(0o640)).unwrap();
        manifest.content["version"] = "1.0.0".into();
        manifest.save_for_init(false).unwrap();
        assert_eq!(mode("package.json"), 0o640);
        let mut other = PackageJson::create(dir);
        other.filename = dir.join("other.json");
        other.content = json!({"name":"other"});
        other.save_for_init(false).unwrap();
        assert_eq!(mode("other.json"), 0o600);
        for (subdir, init, sorted) in [
            ("confirmed-init", true, true),
            ("private-unsorted", false, false),
            ("private-sorted", false, true),
        ] {
            let path = dir.join(subdir);
            fs::create_dir(&path).unwrap();
            let mut nested = PackageJson::create(&path);
            nested.content = json!({"name":"fixture"});
            if init {
                nested.save_for_init(sorted).unwrap();
            } else if sorted {
                nested.save_sorted().unwrap();
            } else {
                nested.save().unwrap();
            }
            assert_eq!(
                fs::metadata(path.join("package.json"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                if init { mode("regular-control") } else { 0o600 }
            );
        }
        return;
    }

    for mask in ["0022", "0027", "0077"] {
        let dir = tempfile::tempdir().unwrap();
        // Do not change umask in the multithreaded Rust test process.
        let output = Command::new("sh")
            .args([
                "-c",
                r#"umask "$1"; shift; exec "$@""#,
                "manifest-mode",
                mask,
            ])
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "new_manifest_uses_process_umask_without_changing_existing_permissions",
            ])
            .env(CHILD, dir.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "umask={mask}: {output:?}");
    }
}
