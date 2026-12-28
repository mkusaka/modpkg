//! npm/cli pack.execWorkspaces and npm-packlist out-of-tree ignore rules.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    fs::create_dir(&root).unwrap();
    fs::create_dir(dir.path().join("home")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","version":"1.0.0","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::write(root.join(".npmignore"), "skip.txt\n").unwrap();
    for (name, path) in [
        ("alpha", "packages/a"),
        ("beta", "packages/b"),
        ("extra", "more"),
        ("outside", "../outside"),
    ] {
        let member = root.join(path);
        fs::create_dir_all(member.join("src")).unwrap();
        fs::write(
            member.join("package.json"),
            serde_json::json!({"name": name, "version":"1.0.0"}).to_string(),
        )
        .unwrap();
        fs::write(member.join("skip.txt"), "ordinary file").unwrap();
        fs::write(member.join("src/index.js"), "module.exports = 1\n").unwrap();
    }
    dir
}

fn isolated(cwd: &Path, home: &Path, cmd: &mut Command) {
    // TEMP on Windows can use an 8.3 alias. Start npm and mod from
    // the same long drive path used by the expected diagnostics and hooks.
    #[cfg(windows)]
    let full = cwd.canonicalize().unwrap();
    #[cfg(windows)]
    let cwd = {
        let name = full.to_str().unwrap();
        std::path::Path::new(name.strip_prefix(r"\\?\").unwrap_or(name))
    };
    cmd.current_dir(cwd).env_clear();
    for key in [
        "PATH",
        "SystemRoot",
        "COMSPEC",
        "PATHEXT",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.env("HOME", home)
        .env("USERPROFILE", home)
        .env("npm_config_userconfig", home.join(".npmrc"));
}

fn manager(cwd: &Path, home: &Path, flags: &[&str], mut cmd: Command) -> String {
    isolated(cwd, home, &mut cmd);
    let output = cmd
        .args([
            "pack",
            "--ignore-scripts",
            "--offline",
            "--dry-run",
            "--silent",
        ])
        .args(flags)
        .output()
        .unwrap();
    assert!(output.status.success(), "{flags:?}: {output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn compare(dir: &tempfile::TempDir, subdir: &str, flags: &[&str]) -> String {
    let cwd = dir.path().join("project").join(subdir);
    let home = dir.path().join("home");
    let actual = manager(&cwd, &home, flags, Command::new(env!("CARGO_BIN_EXE_mod")));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, manager(&cwd, &home, flags, npm), "{flags:?}");
    }
    actual
}

#[test]
fn root_and_selected_members_precede_explicit_directories_in_filter_order() {
    let dir = fixture();
    let flags = [
        "--workspace=beta",
        "--workspace=alpha",
        "--workspace=beta",
        "--include-workspace-root",
        "../outside",
        ".",
        "./more",
    ];
    let names = compare(&dir, "", &flags);
    assert_eq!(
        names.lines().collect::<Vec<_>>(),
        [
            "root-1.0.0.tgz",
            "beta-1.0.0.tgz",
            "alpha-1.0.0.tgz",
            "outside-1.0.0.tgz",
            "extra-1.0.0.tgz"
        ]
    );
    let mut flags = flags.to_vec();
    flags.push("--json");
    let report: Value = serde_json::from_str(&compare(&dir, "", &flags)).unwrap();
    let paths = |name: &str| {
        report[name]["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| file["path"].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    for member in ["alpha", "beta"] {
        assert_eq!(paths(member), ["package.json", "src/index.js"]);
    }
    for other in ["outside", "extra"] {
        assert_eq!(paths(other), ["package.json", "skip.txt", "src/index.js"]);
    }
    assert!(
        !paths("root")
            .iter()
            .any(|name| name.starts_with("packages/"))
    );
}

#[test]
fn implicit_workspace_packs_the_member_even_below_its_directory() {
    let dir = fixture();
    assert_eq!(
        compare(&dir, "packages/b/src", &[]).trim(),
        "beta-1.0.0.tgz"
    );
    let report: Value = serde_json::from_str(&compare(&dir, "packages/b", &["--json"])).unwrap();
    let files = report["beta"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert!(files.iter().all(|file| file["path"] != "skip.txt"));
}

#[cfg(unix)]
#[test]
fn missing_and_live_file_links_are_not_packed_or_followed() {
    use std::os::unix::fs::symlink;
    let dir = fixture();
    let member = dir.path().join("project/packages/a");
    symlink("missing.js", member.join("dangling.js")).unwrap();
    symlink("src/index.js", member.join("linked.js")).unwrap();
    let report: Value =
        serde_json::from_str(&compare(&dir, "", &["--json", "--workspace=alpha"])).unwrap();
    let files = report["alpha"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert!(
        files
            .iter()
            .all(|file| file["path"] == "package.json" || file["path"] == "src/index.js")
    );
    assert_eq!(
        fs::read_link(member.join("dangling.js")).unwrap(),
        Path::new("missing.js")
    );
}

#[test]
fn root_script_policy_applies_from_member_and_nested_cwd() {
    for (subdir, flags, executes, warning) in [
        ("packages/b", &[][..], false, true),
        ("packages/b/src", &[], false, true),
        ("packages/b", &["--no-ignore-scripts"], true, true),
        ("packages/b", &["--no-workspaces"], true, false),
        (
            "packages/b",
            &["--no-workspaces", "--ignore-scripts"],
            false,
            false,
        ),
    ] {
        let check = |mut cmd: Command, name: &str| {
            let dir = fixture();
            let home = dir.path().join("home");
            let root = dir.path().join("project");
            let member = root.join("packages/b");
            let dest = dir.path().join("dist");
            fs::create_dir(&dest).unwrap();
            fs::write(root.join(".npmrc"), "ignore-scripts=true\n").unwrap();
            fs::write(member.join(".npmrc"), "ignore-scripts=false\n").unwrap();
            fs::write(
                member.join("package.json"),
                r#"{"name":"beta","version":"1.0.0","scripts":{"prepack":"node write.cjs"}}"#,
            )
            .unwrap();
            fs::write(
                member.join("write.cjs"),
                "require('node:fs').writeFileSync('marker', process.env.npm_command)\n",
            )
            .unwrap();
            isolated(&root.join(subdir), &home, &mut cmd);
            let output = cmd
                .args([
                    "pack",
                    "--offline",
                    "--no-foreground-scripts",
                    "--loglevel=warn",
                    "--pack-destination",
                ])
                .arg(&dest)
                .args(flags)
                .output()
                .unwrap();
            assert!(output.status.success(), "{subdir} {flags:?}: {output:?}");
            assert!(dest.join("beta-1.0.0.tgz").is_file());
            assert_eq!(
                String::from_utf8(output.stdout).unwrap().trim(),
                "beta-1.0.0.tgz"
            );
            let stderr = String::from_utf8(output.stderr).unwrap();
            if warning {
                assert!(
                    stderr.contains(&format!("{name} warn config ignoring workspace config at ")),
                    "{stderr}"
                );
                assert!(stderr.trim_end().ends_with(".npmrc"), "{stderr}");
            } else {
                assert!(stderr.is_empty(), "{stderr}");
            }
            assert_eq!(
                member.join("marker").exists(),
                executes,
                "{subdir} {flags:?}"
            );
            if executes {
                assert_eq!(fs::read_to_string(member.join("marker")).unwrap(), "pack");
            }
        };
        check(Command::new(env!("CARGO_BIN_EXE_mod")), "mod");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            check(npm, "npm");
        }
    }
}

// Direct source checks are intentionally stricter than npm's open().
// A symlink may be an ordinary ignored payload, never a trusted input.
#[cfg(unix)]
#[test]
fn require_regular_input_manifest_and_tarball_even_when_target_is_missing() {
    use std::os::unix::fs::symlink;
    let dir = fixture();
    let home = dir.path().join("home");
    let root = dir.path().join("project");
    for live in [false, true] {
        let target = if live { "package.json" } else { "missing" };
        let subdir = if live { "linked" } else { "broken" };
        let source = root.join(subdir);
        fs::create_dir(&source).unwrap();
        symlink(format!("../{target}"), source.join("package.json")).unwrap();
        symlink(format!("../{target}"), source.join("input.tgz")).unwrap();
        for (spec, expected) in [
            (format!("./{subdir}"), "expected regular package.json"),
            (
                format!("./{subdir}/input.tgz"),
                "Expected regular tarball file",
            ),
        ] {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
            isolated(&root, &home, &mut cmd);
            let out = cmd
                .args([
                    "pack",
                    "--offline",
                    "--allow-file=all",
                    "--ignore-scripts",
                    &spec,
                ])
                .output()
                .unwrap();
            assert!(!out.status.success(), "{out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains(expected),
                "{out:?}"
            );
            assert!(out.stdout.is_empty());
            assert!(!root.join("root-1.0.0.tgz").exists());
        }
    }
}

#[test]
fn prefix_selects_workspaces_but_preserves_the_invocation_directory_for_pack() {
    for (args, name, subdir) in [
        (&["--prefix", "project", "pack"][..], "caller", ""),
        (
            &["pack", "--prefix=project", "./outside"],
            "outside",
            "outside",
        ),
        (
            &["--prefix", "project", "pack", "--workspace=beta"],
            "beta",
            "project/packages/b",
        ),
    ] {
        let check = |mut cmd: Command| {
            let dir = fixture();
            let cwd = dir.path();
            let dest = cwd.join("dist");
            fs::create_dir(&dest).unwrap();
            fs::create_dir(cwd.join("project/dist")).unwrap();
            fs::write(cwd.join("omit"), "skip.txt\n").unwrap();
            fs::write(cwd.join("project/omit"), "src/index.js\n").unwrap();
            fs::write(
                cwd.join("package.json"),
                r#"{"name":"caller","version":"1.0.0"}"#,
            )
            .unwrap();
            fs::write(cwd.join(".npmignore"), "project/\noutside/\nhome/\ndist/\n").unwrap();
            let source = cwd.join(subdir);
            let manifest = source.join("package.json");
            let mut pkg: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
            pkg["scripts"] = serde_json::json!({"prepack":"node check.cjs"});
            fs::write(manifest, pkg.to_string()).unwrap();
            fs::write(source.join("check.cjs"), r#"const fs = require('node:fs')
const path = require('node:path')
const relative = path.relative(fs.realpathSync(process.env.INIT_CWD), process.cwd())
const prefix = path.relative(fs.realpathSync(process.env.INIT_CWD), fs.realpathSync(process.env.npm_config_local_prefix))
fs.writeFileSync('hook-result', JSON.stringify([relative.split(path.sep).join('/'), prefix.split(path.sep).join('/'), process.env.COLOR]))
"#).unwrap();
            isolated(cwd, &cwd.join("home"), &mut cmd);
            let output = cmd
                .args(args)
                .args([
                    "--offline",
                    "--color=always",
                    "--no-foreground-scripts",
                    "--json",
                    "--global-ignore-file",
                    "omit",
                    "--pack-destination",
                    "dist",
                ])
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}: {output:?}");
            let report: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(report.as_object().unwrap().len(), 1);
            let filename = format!("{name}-1.0.0.tgz");
            assert_eq!(report[name]["filename"], filename, "{args:?}: {report}");
            assert!(dest.join(&filename).is_file());
            assert!(!cwd.join("project/dist").join(&filename).exists());
            let env: Value =
                serde_json::from_slice(&fs::read(source.join("hook-result")).unwrap()).unwrap();
            assert_eq!(env, serde_json::json!([subdir, "project", "1"]));
            if !subdir.is_empty() {
                let files = report[name]["files"].as_array().unwrap();
                assert!(!files.iter().any(|f| f["path"] == "skip.txt"), "{report}");
                assert!(
                    files.iter().any(|f| f["path"] == "src/index.js"),
                    "{report}"
                );
            }
            report
        };
        let actual = check(Command::new(env!("CARGO_BIN_EXE_mod")));
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            assert_eq!(actual, check(npm), "{args:?}");
        }
    }
}

#[test]
fn explicit_prefix_preserves_relative_filters_without_ascending_to_siblings() {
    let dir = fixture();
    let root = dir.path().join("project");
    assert_eq!(
        compare(&dir, "packages/b", &["--prefix=../..", "--workspace=../a"]).trim(),
        "alpha-1.0.0.tgz"
    );
    assert_eq!(
        compare(&dir, "packages/b", &["--workspace=alpha"]).trim(),
        "alpha-1.0.0.tgz"
    );
    fs::write(
        root.join("packages/b/package.json"),
        r#"{"name":"beta","version":"1.0.0","scripts":{"prepack":"echo ran > marker"}}"#,
    )
    .unwrap();
    let check = |mut cmd: Command| {
        isolated(&root, &dir.path().join("home"), &mut cmd);
        let out = cmd
            .args([
                "pack",
                "--offline",
                "--prefix",
                "packages/a",
                "--workspace=beta",
            ])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.contains("No workspaces found"), "{stderr}");
        assert!(stderr.contains("--workspace=beta"), "{stderr}");
        assert!(!root.join("packages/b/marker").exists());
        assert!(!root.join("beta-1.0.0.tgz").exists());
        assert!(!root.join("packages/a/beta-1.0.0.tgz").exists());
    };
    check(Command::new(env!("CARGO_BIN_EXE_mod")));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        check(npm);
    }
}

#[test]
fn operand_boundary_preserves_explicit_paths_and_workspace_dots() {
    let dir = fixture();
    assert_eq!(
        compare(&dir, "", &["--workspace=beta", "--", ".", "../outside"])
            .lines()
            .collect::<Vec<_>>(),
        ["beta-1.0.0.tgz", "outside-1.0.0.tgz"]
    );
    assert_eq!(
        compare(&dir, "", &["--", "./more"]).trim(),
        "extra-1.0.0.tgz"
    );
    let root = dir.path().join("project");
    let literal = "--prefix=member/sub/dir";
    fs::create_dir_all(root.join("--prefix=member/sub")).unwrap();
    fs::rename(root.join("more"), root.join(literal)).unwrap();
    assert_eq!(
        compare(&dir, "", &["---", literal]).trim(),
        "extra-1.0.0.tgz"
    );
}

#[test]
fn root_files_can_include_one_file_from_a_selected_member() {
    let dir = fixture();
    let root = dir.path().join("project");
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","version":"1.0.0","workspaces":["packages/*"],"files":["packages/b/src/index.js"]}"#,
    )
    .unwrap();
    let report: Value = serde_json::from_str(&compare(
        &dir,
        "",
        &["--workspace=beta", "--include-workspace-root", "--json"],
    ))
    .unwrap();
    for (name, path) in [
        ("root", "packages/b/src/index.js"),
        ("beta", "src/index.js"),
    ] {
        let files = report[name]["files"].as_array().unwrap();
        assert_eq!(files.len(), 2, "{report}");
        assert_eq!(files[0]["path"], "package.json");
        assert_eq!(files[1]["path"], path);
    }
}

#[test]
fn nested_ignores_observe_workspace_package_boundaries() {
    let dir = fixture();
    let root = dir.path().join("project");
    fs::rename(root.join("more"), dir.path().join("other")).unwrap();
    for member in ["packages/a", "packages/b"] {
        let member = root.join(member);
        fs::write(member.join(".npmignore"), "!skip.txt\nnested.txt\n").unwrap();
        fs::write(member.join("src/.npmignore"), "index.js\n!nested.txt\n").unwrap();
        fs::write(member.join("src/nested.txt"), "nested").unwrap();
    }
    let flags = ["--workspace=alpha", "--include-workspace-root", "--json"];
    let report: Value = serde_json::from_str(&compare(&dir, "", &flags)).unwrap();
    let paths = |name: &str| {
        report[name]["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| file["path"].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        paths("root"),
        [
            "package.json",
            "packages/b/package.json",
            "packages/b/src/nested.txt"
        ]
    );
    assert_eq!(
        paths("alpha"),
        ["package.json", "skip.txt", "src/nested.txt"]
    );
}

#[test]
fn nested_package_exclusions_still_protect_private_files() {
    let dir = fixture();
    let root = dir.path().join("project");
    for member in ["packages/b", "more"] {
        fs::write(root.join(member).join(".npmignore"), "private.txt\n").unwrap();
        fs::write(root.join(member).join("private.txt"), "excluded").unwrap();
    }
    // npm 12 includes private.txt here. Retain the stricter local exclusion.
    let report: Value = serde_json::from_str(&manager(
        &root,
        &dir.path().join("home"),
        &["--workspace=alpha", "--include-workspace-root", "--json"],
        Command::new(env!("CARGO_BIN_EXE_mod")),
    ))
    .unwrap();
    let paths = report["root"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap())
        .collect::<Vec<_>>();
    for member in ["packages/b", "more"] {
        assert!(paths.contains(&format!("{member}/package.json").as_str()));
        assert!(!paths.contains(&format!("{member}/private.txt").as_str()));
    }
}
