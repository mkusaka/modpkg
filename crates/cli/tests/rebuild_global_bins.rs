//! Global rebuild has its own script policy and requires explicit force.
use std::{fs, process::Command};

#[test]
fn force_for_global_bins_does_not_bypass_script_policy() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path();
    let prefix = cwd.join("prefix");
    let (lib, file) = if cfg!(windows) {
        (prefix.clone(), prefix.join("foo.cmd"))
    } else {
        (prefix.join("lib"), prefix.join("bin/foo"))
    };
    let pkg = lib.join("node_modules/foo");
    fs::create_dir_all(&pkg).unwrap();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        pkg.join("package.json"),
        r#"{"name":"foo","version":"1.2.3","bin":"foo.js","scripts":{"preinstall":"echo ran > marker"}}"#,
    )
    .unwrap();
    fs::write(pkg.join("foo.js"), "#!/usr/bin/env node\n").unwrap();
    fs::write(cwd.join(".npmrc"), "force=true\n").unwrap();
    fs::write(&file, "existing").unwrap();
    let invoke = |flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(cwd)
            .args(["rebuild", "--global", "--prefix"])
            .arg(&prefix)
            .args(flags)
            .output()
            .unwrap()
    };

    let blocked = invoke(&[]);
    assert!(!blocked.status.success());
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("EEXIST"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "existing");
    let strict = invoke(&["--force", "--strict-allow-scripts"]);
    assert!(!strict.status.success());
    assert!(String::from_utf8_lossy(&strict.stderr).contains("--strict-allow-scripts"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "existing");
    let forced = invoke(&["--force"]);
    assert!(
        forced.status.success(),
        "{}",
        String::from_utf8_lossy(&forced.stderr)
    );
    assert_ne!(fs::read_to_string(file).unwrap(), "existing");
    assert!(!pkg.join("marker").exists());
}
