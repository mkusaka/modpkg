//! npm ci runs root preinstall after cleanup but before installing packages.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::fs;

#[test]
fn clean_preinstall_preserves_only_regular_non_conflicting_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pkg =
        json!({"name":"project","workspaces":["app"],"scripts":{"preinstall":"node check.cjs"}});
    let app = json!({"name":"app","version":"1.0.0"});
    for (base, manifest) in [("", &pkg), ("app", &app)] {
        let dir = root.join(base);
        fs::create_dir_all(dir.join("node_modules")).unwrap();
        fs::write(dir.join("node_modules/old"), "old").unwrap();
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    }
    let lock = json!({"lockfileVersion":3,"packages":{
        "":pkg,"app":app,"node_modules/app":{"link":true,"resolved":"app"}
    }});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    fs::write(
        root.join("check.cjs"),
        r#"
const fs = require('node:fs')
for (const path of ['node_modules', 'app/node_modules']) {
  if (fs.readdirSync(path).length) throw Error('not clean')
  fs.writeFileSync(path + '/.marker', path)
  fs.writeFileSync(path + '/.package-lock.json', 'invalid')
  if (process.platform !== 'win32') fs.symlinkSync('../package.json', path + '/.link')
}
fs.writeFileSync('node_modules/app', 'conflict')
"#,
    )
    .unwrap();
    Arborist::new(root)
        .with_clean_before_scripts()
        .reify_with_options(
            ReifyOptions {
                run_root_scripts: true,
                ..Default::default()
            },
            |_, _| panic!("workspace link needs no archive"),
        )
        .unwrap();
    for path in ["node_modules", "app/node_modules"] {
        let dir = root.join(path);
        assert_eq!(fs::read_to_string(dir.join(".marker")).unwrap(), path);
        assert!(dir.join(".link").symlink_metadata().is_err());
        assert!(!dir.join("old").exists());
    }
    assert!(root.join("node_modules/app/package.json").is_file());
    assert!(!root.join("app/node_modules/.package-lock.json").exists());
    let hidden: Value =
        serde_json::from_slice(&fs::read(root.join("node_modules/.package-lock.json")).unwrap())
            .unwrap();
    assert_eq!(hidden["packages"]["node_modules/app"]["link"], true);
}

#[test]
fn ci_cleans_existing_member_modules_without_creating_missing_directories() {
    check_member_directories(false);
}

#[test]
fn install_retains_existing_member_directories_without_reusing_obsolete_packages() {
    check_member_directories(true);
}

fn check_member_directories(incremental: bool) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pkg = json!({"name":"project","workspaces":["packages/*"]});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let mut lock = json!({"lockfileVersion":3,"packages":{"":pkg}});
    for name in ["existing", "empty", "absent"] {
        let path = format!("packages/{name}");
        let dir = root.join(&path);
        let member = json!({"name":name,"version":"1.0.0"});
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), member.to_string()).unwrap();
        lock["packages"][&path] = member;
        lock["packages"][format!("node_modules/{name}")] = json!({"link":true,"resolved":path});
    }
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let modules = root.join("packages/existing/node_modules");
    let empty = root.join("packages/empty/node_modules");
    fs::create_dir(&empty).unwrap();
    fs::create_dir_all(modules.join("obsolete")).unwrap();
    fs::write(
        modules.join("obsolete/package.json"),
        r#"{"name":"obsolete","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::create_dir_all(modules.join(".cache")).unwrap();
    fs::write(modules.join(".cache/asset"), "stale").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&modules, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let arb = Arborist::new(root);
    if incremental {
        let (_, reused) = arb
            .reify_incremental(arb.load_virtual().unwrap(), Default::default(), |_, _| {
                panic!("no archive needed")
            })
            .unwrap();
        assert!(!reused);
        assert_eq!(fs::read(modules.join(".cache/asset")).unwrap(), b"stale");
    } else {
        arb.reify(|_, _| panic!("no archive needed")).unwrap();
    }
    assert!(modules.is_dir());
    assert!(!modules.join("obsolete").exists());
    assert_eq!(
        fs::read_dir(&modules).unwrap().count(),
        usize::from(incremental)
    );
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);
    assert!(!root.join("packages/absent/node_modules").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&modules).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
}
