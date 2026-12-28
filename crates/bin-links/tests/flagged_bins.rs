use modpkg_bin_links::{BinLinks, owned_local_paths, owned_paths};
use serde_json::json;
use std::fs;

#[test]
fn flagged_bins_remain_owned_after_crlf_conversion() {
    let root = tempfile::tempdir().unwrap();
    let pkg = root.path().join("prefix/node_modules/@scope/tool");
    fs::create_dir_all(pkg.join("lib")).unwrap();
    let manifest = json!({"name":"@scope/tool", "bin":{"tool":"lib/cli.js"}});
    let source = pkg.join("lib/cli.js");
    for global in [false, true] {
        let line = "#!/usr/bin/env -S node --enable-source-maps";
        fs::write(&source, format!("{line}\r\nconsole.log(1)\r\n")).unwrap();
        let linked = BinLinks::default()
            .link(&pkg, &manifest, global, global, false)
            .unwrap();
        assert_eq!(linked.len(), if cfg!(windows) { 3 } else { 1 });
        assert_eq!(
            fs::read_to_string(&source).unwrap(),
            format!("{line}\nconsole.log(1)\r\n")
        );
        let owned = if global {
            owned_paths
        } else {
            owned_local_paths
        };
        assert_eq!(owned(&pkg, &manifest).unwrap(), linked);
        #[cfg(windows)]
        {
            for file in &linked {
                let shim = fs::read_to_string(file).unwrap();
                assert!(shim.contains(" --enable-source-maps "));
            }
            let cmd = &linked[1];
            fs::write(cmd, "unrelated launcher").unwrap();
            assert_eq!(
                owned(&pkg, &manifest).unwrap(),
                [linked[0].clone(), linked[2].clone()]
            );
            if global {
                let error = BinLinks::default()
                    .link(&pkg, &manifest, true, true, false)
                    .unwrap_err();
                assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
                assert_eq!(fs::read_to_string(cmd).unwrap(), "unrelated launcher");
            }
        }
    }
}
