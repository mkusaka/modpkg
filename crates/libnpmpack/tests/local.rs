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

// The gzip digest comes from npm 12.2.3 pack of this exact ordinary fixture.
// npm's packlist filter sees the unprefixed path ("bin/tool.js"), while the
// tar member itself is named "package/bin/tool.js".
#[test]
fn nested_bin_mode_matches_the_pinned_directory_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest =
        json!({"name":"pkg-nested-object","version":"1.0.0","bin":{"tool":"bin/tool.js"}});
    fs::write(
        root.join("package.json"),
        serde_json::to_string_pretty(&manifest).unwrap() + "\n",
    )
    .unwrap();
    for path in [
        "cli.js",
        "bin/tool.js",
        "bin/ready.js",
        "src/a.js",
        "docs/a.md",
        "LICENSE",
        "README.md",
    ] {
        let dest = root.join(path);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(&dest, format!("fixture {path}\n")).unwrap();
    }
    let options = Options {
        dry_run: true,
        destination: root.into(),
        ignore_scripts: true,
        foreground: false,
        workspace_prefix: None,
        global_ignore_file: None,
    };
    let archive = Package::load(root).unwrap().archive(&options, &[]).unwrap();
    let files = archive.contents["files"].as_array().unwrap();
    assert_eq!(
        files.iter().find(|f| f["path"] == "bin/tool.js").unwrap()["mode"],
        0o644
    );
    assert_eq!(
        modpkg_ssri::from_data(&archive.data, "sha256")
            .unwrap()
            .hex_digest(),
        "3383e8c8e7a6d7f2eb0a1e379fb9573c02d857bab2a2cd3b095f8f63cc53f6c7"
    );
}
