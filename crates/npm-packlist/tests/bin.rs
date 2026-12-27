//! npm-packlist/test/bin.js. A successful Result is the example's zero exit status.
#[path = "../examples/npm-packlist/args.rs"]
mod args;
use std::fs;

fn run(args: &[&str]) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("lib")).unwrap();
    fs::write(root.join("package.json"), r#"{"files":["index.js","lib"]}"#).unwrap();
    for path in [
        "README.md",
        "LICENSE.txt",
        "index.js",
        "lib/index.js",
        "lib/cat.js",
        "lib/dog.js",
        "lib/chai.js",
        "ignore.js",
    ] {
        fs::write(root.join(path), "").unwrap();
    }
    args::run(root, args).unwrap()
}

#[test]
fn no_args() {
    assert_eq!(
        run(&[]),
        "lib/cat.js\nlib/chai.js\nlib/dog.js\nindex.js\nlib/index.js\npackage.json\nREADME.md\nLICENSE.txt\n"
    );
}
#[test]
fn sort() {
    for arg in ["--sort", "-s"] {
        assert_eq!(
            run(&[arg]),
            "index.js\nlib/cat.js\nlib/chai.js\nlib/dog.js\nlib/index.js\nLICENSE.txt\npackage.json\nREADME.md\n"
        );
    }
}
#[test]
fn dir_argument() {
    assert_eq!(
        run(&["."]),
        "> .\n  lib/cat.js\n  lib/chai.js\n  lib/dog.js\n  index.js\n  lib/index.js\n  package.json\n  README.md\n  LICENSE.txt\n"
    );
}
#[test]
fn help() {
    assert!(run(&["-h"]).starts_with("usage: npm-packlist"));
}
