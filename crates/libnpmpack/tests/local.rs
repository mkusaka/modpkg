//! Archive and hook checks from workspaces/libnpmpack/test/index.js.
use flate2::read::GzDecoder;
use modpkg_libnpmpack::{Options, Package};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, io::Read};

#[test]
fn local_archive_is_reproducible_and_portable() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let manifest = json!({"name":"@scope/pkg","version":"1.0.0","bin":"bin.js",
      "patchedDependencies":{"a":"test.patch"}});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    fs::write(root.join("bin.js"), "#!/usr/bin/env node\n").unwrap();
    fs::write(root.join("test.patch"), "excluded").unwrap();
    let long = format!("{}.txt", "a".repeat(104));
    fs::write(root.join(&long), "long").unwrap();
    let pkg = Package::load(&root).unwrap();
    let opts = Options {
        destination: root.clone(),
        workspace_prefix: None,
        global_ignore_file: None,
        dry_run: false,
        ignore_scripts: true,
        foreground: false,
    };
    let output = pkg.pack(&opts).unwrap();
    let path = root.join("scope-pkg-1.0.0.tgz");
    let bytes = fs::read(&path).unwrap();
    assert_eq!(pkg.pack(&opts).unwrap(), output);
    assert_eq!(bytes, fs::read(&path).unwrap());
    let mut files = BTreeMap::new();
    let mut archive = tar::Archive::new(GzDecoder::new(bytes.as_slice()));
    for entry in archive.entries().unwrap() {
        let mut file = entry.unwrap();
        let path = file.path().unwrap().to_string_lossy().replace('\\', "/");
        let header = file.header();
        assert_eq!(header.mtime().unwrap(), 499_162_500);
        // Portable node-tar omits ownership instead of encoding numeric zero.
        assert_eq!(&header.as_bytes()[108..124], &[0; 16]);
        assert_eq!(
            header.mode().unwrap(),
            if path == "package/bin.js" {
                0o755
            } else {
                0o644
            }
        );
        let mut data = String::new();
        file.read_to_string(&mut data).unwrap();
        files.insert(path, data);
    }
    assert_eq!(files.len(), 3);
    assert_eq!(files["package/bin.js"], "#!/usr/bin/env node\n");
    assert_eq!(files[&format!("package/{long}")], "long");
    let bundled: Value = serde_json::from_str(&files["package/package.json"]).unwrap();
    assert!(bundled.get("patchedDependencies").is_none());
    assert_eq!(
        fs::read_to_string(root.join("package.json")).unwrap(),
        manifest.to_string()
    );
}

#[test]
fn lifecycle_order_and_ignore_scripts() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let manifest = json!({"name":"package","version":"2.0.0","scripts":{
        "prepack":"echo prepack>>log",
        "prepare":"echo prepare>>log",
        "postpack":"echo postpack>>log"}});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    let pkg = Package::load(&root).unwrap();
    let mut opts = Options {
        destination: root.clone(),
        workspace_prefix: None,
        global_ignore_file: None,
        dry_run: true,
        ignore_scripts: true,
        foreground: false,
    };
    pkg.pack(&opts).unwrap();
    assert!(!root.join("log").exists());
    opts.ignore_scripts = false;
    let output = pkg.pack(&opts).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("log"))
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["prepack", "prepare", "postpack"]
    );
    assert_eq!(output["entryCount"], 2);
    assert!(!root.join(pkg.filename()).exists());
}
