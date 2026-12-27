//! npm/bin-links test/{is-windows,bin-target,man-target,get-paths}.js.
//! get-paths.json pairs the two upstream path inputs with their TAP snapshots.
use modpkg_bin_links::Platform;
use serde_json::{Value, json};
use std::path::Path;

#[test]
fn is_windows() {
    assert_eq!(Platform::native().is_windows(), cfg!(windows));
    for name in ["posix", "win32", "linux", "darwin"] {
        assert_eq!(Platform::from_node(name).is_windows(), name == "win32");
    }
}

#[test]
fn bin_target() {
    use Platform::{Posix, Windows};
    let path = Path::new("/path/to/node_modules/foo");
    for (platform, top) in [(Windows, "/path/to"), (Posix, "/path/bin")] {
        assert_eq!(platform.bin_target(path, true).unwrap(), Path::new(top));
        assert_eq!(
            platform.bin_target(path, false).unwrap(),
            Path::new("/path/to/node_modules/.bin")
        );
    }
}

#[test]
fn man_target() {
    let path = Path::new("/path/to/node_modules/foo");
    for platform in [Platform::Windows, Platform::Posix] {
        assert_eq!(platform.man_target(path, false).unwrap(), None);
    }
    assert_eq!(Platform::Windows.man_target(path, true).unwrap(), None);
    assert_eq!(
        Platform::Posix.man_target(path, true).unwrap().as_deref(),
        Some(Path::new("/path/share/man"))
    );
}

#[test]
fn get_paths() {
    let rows: Vec<Value> = serde_json::from_str(include_str!("get-paths.json")).unwrap();
    assert_eq!(rows.len(), 48);
    for row in rows {
        let platform = Platform::from_node(row["platform"].as_str().unwrap());
        let top = row["top"].as_bool().unwrap();
        let global = row["global"].as_bool().unwrap();
        let path = row["path"].as_str().unwrap();
        let pkg = match row["pkg"].as_str().unwrap() {
            "both" => json!({"name":"both","bin":{"foo":"bar"},"man":["foo.1.gz"]}),
            "nobin" => json!({"name":"nobin","man":["foo.1.gz"]}),
            "badman" => json!({"name":"badman","man":["hello.txt"]}),
            name => panic!("unknown fixture {name}"),
        };
        let actual = platform.rendered_paths(path, &pkg, top, global).unwrap();
        assert_eq!(json!(actual), row["expected"], "{row}");
    }
}

#[test]
fn normalizes_bin_keys() {
    let pkg = json!({"name":"evil","bin":{
        "../../../sentinel":"bin/traversal.js",
        "/tmp/absolute":"bin/absolute.js",
        r"..\..\windows":"bin/windows.js",
        r"C:\outside\drive":"bin/drive.js",
        "invalid":123
    }});
    let original = pkg.clone();
    for (platform, root, separator) in [
        (Platform::Windows, r"c:\path\to\project\node_modules", "\\"),
        (Platform::Posix, "/path/to/project/node_modules", "/"),
    ] {
        let path = format!("{root}{separator}evil");
        let mut expected = Vec::new();
        for key in ["sentinel", "absolute", "windows", "drive"] {
            let bin = format!("{root}{separator}.bin{separator}{key}");
            expected.push(bin.clone());
            if platform == Platform::Windows {
                expected.push(format!("{bin}.cmd"));
                expected.push(format!("{bin}.ps1"));
            }
        }
        let actual = platform.rendered_paths(&path, &pkg, false, false).unwrap();
        assert_eq!(actual, expected);
        assert_eq!(pkg, original);
    }
}
