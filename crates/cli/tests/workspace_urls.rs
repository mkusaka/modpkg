//! Workspace booleans for npm/cli lib/package-url-cmd.js.
use std::{fs, process::Command};

#[test]
fn workspace_urls_use_explicit_and_implicit_filters_without_opening_a_browser() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for (folder, name) in [("", "root"), ("p/a", "a"), ("p/b", "b")] {
        let dir = root.join(folder);
        fs::create_dir_all(&dir).unwrap();
        let mut pkg = serde_json::json!({
            "name": name, "version": "1.0.0",
            "homepage": format!("https://example.invalid/{name}/"),
            "bugs": {"url": format!("https://example.invalid/{name}/issues")}
        });
        if folder.is_empty() {
            pkg["workspaces"] = serde_json::json!(["p/*"]);
        }
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    let check = |cwd: &str, args: &[&str], suffix: &str, names: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root.join(cwd))
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true")
            .args(args)
            .arg("--browser=false")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?} {output:?}");
        let urls = String::from_utf8(output.stdout).unwrap();
        let found: Vec<_> = urls.lines().filter(|s| s.starts_with("https://")).collect();
        let expected: Vec<_> = names
            .iter()
            .map(|name| format!("https://example.invalid/{name}/{suffix}"))
            .collect();
        assert_eq!(found, expected, "{args:?}");
    };
    check("", &["--ws", "true", "home"], "", &["a", "b"]);
    check("", &["docs", "--workspaces", "false"], "", &["root"]);
    check(
        "",
        &["--no-workspaces", "false", "issues", "--iwr", "true"],
        "issues",
        &["root", "a", "b"],
    );
    check("p/b", &["docs", "--iwr", "true"], "", &["root", "b"]);
    check("p/b", &["--ws", "false", "bugs"], "issues", &["b"]);
}
