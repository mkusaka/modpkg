//! Link layouts and assertions from npm/cli test/lib/commands/link.js.
//! Every global registration uses a dedicated temporary prefix.
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
fn package(path: &Path, name: &str) {
    fs::create_dir_all(path).unwrap();
    fs::write(
        path.join("package.json"),
        json!({"name":name,"version":"1.0.0"}).to_string(),
    )
    .unwrap();
}
fn manifest(dir: &Path) -> Value {
    serde_json::from_slice(&fs::read(dir.join("package.json")).unwrap()).unwrap()
}
fn project() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let app = d.path().join("prefix");
    package(&app, "test-pkg-link");
    package(&app.join("packages/x"), "x");
    let mut p = manifest(&app);
    p["workspaces"] = json!(["packages/*"]);
    fs::write(app.join("package.json"), p.to_string()).unwrap();
    d
}
fn modules(prefix: &Path) -> PathBuf {
    prefix.join(if cfg!(windows) {
        "node_modules"
    } else {
        "lib/node_modules"
    })
}
fn run(app: &Path, prefix: &Path, args: &[&str], ok: bool) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(app)
        .env("HOME", app)
        .env("USERPROFILE", app)
        .env("npm_config_prefix", prefix)
        .args(["link", "--offline", "--prefix"])
        .arg(prefix)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.success(), ok, "{args:?} {output:?}");
    String::from_utf8_lossy(&output.stderr).into_owned()
}
fn check(link: &Path, target: &Path) {
    assert!(link.is_symlink(), "{link:?}");
    assert_eq!(link.canonicalize().unwrap(), target.canonicalize().unwrap());
}
#[test]
fn global_registration() {
    let d = project();
    let root = d.path();
    let p = root.join("global");
    let app = root.join("prefix");
    run(&app, &p, &[], true);
    check(&modules(&p).join("test-pkg-link"), &app);
    run(&app, &p, &["-w", "x"], true);
    check(&modules(&p).join("x"), &app.join("packages/x"));
    assert!(!app.join("node_modules").exists());
}
#[test]
fn hash_path() {
    let d = project();
    let p = d.path().join("global");
    let app = d.path().join("i_like_#_in_my_paths/test-pkg-link");
    package(&app, "test-pkg-link");
    run(&app, &p, &[], true);
    check(&modules(&p).join("test-pkg-link"), &app);
}
#[test]
fn file_dependency() {
    let d = project();
    let p = d.path().join("global");
    let app = d.path().join("prefix");
    let target = d.path().join("other/mylink");
    package(&target, "mylink");
    run(&app, &p, &["file:../other/mylink"], true);
    check(&app.join("node_modules/mylink"), &target);
}
#[test]
fn mixed_packages() {
    for ws in [false, true] {
        let d = project();
        let p = d.path().join("global");
        let app = d.path().join("prefix");
        let local = app.join("node_modules");
        let other = d.path().join("other");
        for (name, dir) in [
            ("test-pkg-link", "test-pkg-link"),
            ("@myscope/linked", "scoped-linked"),
        ] {
            package(&other.join(dir), name);
            run(&other.join(dir), &p, &[], true);
        }
        for name in ["@myscope/bar", "a"] {
            package(&modules(&p).join(name), name);
        }
        package(&other.join("link-me-too"), "link-me-too");
        let mut args = vec![
            "test-pkg-link",
            "@myscope/linked",
            "@myscope/bar",
            "a",
            "file:../other/link-me-too",
        ];
        if ws {
            args.extend(["-w", "x"])
        }
        run(&app, &p, &args, true);
        check(&local.join("test-pkg-link"), &other.join("test-pkg-link"));
        check(&local.join("@myscope/linked"), &other.join("scoped-linked"));
        check(&local.join("link-me-too"), &other.join("link-me-too"));
        for name in ["@myscope/bar", "a"] {
            check(&local.join(name), &modules(&p).join(name));
        }
        if ws {
            check(&local.join("x"), &app.join("packages/x"))
        } else {
            assert!(!local.join("x").exists())
        }
    }
}
#[test]
fn workspace_save() {
    let d = project();
    let p = d.path().join("global");
    let app = d.path().join("prefix");
    let ws = app.join("packages/x");
    package(&modules(&p).join("a"), "a");
    let before = manifest(&app);
    run(&app, &p, &["--workspace=x", "--save", "a"], true);
    assert_eq!(manifest(&app), before);
    let member = manifest(&ws);
    let spec = member["dependencies"]["a"]
        .as_str()
        .unwrap()
        .strip_prefix("file:")
        .unwrap();
    assert!(spec.starts_with("../"), "{spec}");
    assert_eq!(
        ws.join(spec).canonicalize().unwrap(),
        modules(&p).join("a").canonicalize().unwrap()
    );
}
#[test]
fn global_to_local() {
    for mode in ["default", "nosave", "alias"] {
        let d = project();
        let p = d.path().join("global");
        let app = d.path().join("prefix");
        let source = d.path().join("other/scoped-linked");
        package(&source, "@myscope/linked");
        run(&source, &p, &[], true);
        let mut argv = vec!["@myscope/linked"];
        if mode == "nosave" {
            argv.push("--no-save")
        }
        let alias = d.path().join("alias");
        let prefix = if mode == "alias" {
            #[cfg(unix)]
            std::os::unix::fs::symlink(&p, &alias).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_dir(&p, &alias).unwrap();
            &alias
        } else {
            &p
        };
        run(&app, prefix, &argv, true);
        assert!(manifest(&app).get("dependencies").is_none());
        check(&app.join("node_modules/@myscope/linked"), &source);
    }
}
#[test]
fn no_prune() {
    let d = project();
    let p = d.path().join("global");
    let app = d.path().join("prefix");
    let existing = app.join("node_modules/foo");
    package(&existing, "foo");
    package(&modules(&p).join("linked"), "linked");
    run(&app, &p, &["linked"], true);
    assert_eq!(manifest(&existing)["name"], "foo");
}
#[test]
fn global_flag() {
    let d = project();
    let p = d.path().join("global");
    let log = run(&d.path().join("prefix"), &p, &["--global"], false);
    assert!(log.contains("link should never be --global"), "{log}");
    assert!(!p.exists());
}
#[test]
fn completion() {
    let d = project();
    let p = d.path().join("global");
    for name in ["foo", "bar", "lorem", "ipsum"] {
        fs::create_dir_all(modules(&p).join(name)).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(d.path().join("prefix"))
        .env("HOME", d.path())
        .env("USERPROFILE", d.path())
        .env("npm_config_prefix", p)
        .env("COMP_CWORD", "2")
        .env("COMP_POINT", "9")
        .env("COMP_LINE", "mod link ")
        .args(["completion", "--", "mod", "link", ""])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["bar", "foo", "ipsum", "lorem"]
    );
}
