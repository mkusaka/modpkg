//! npm/cli test/lib/commands/{explain,explore,rebuild}.js on an isolated local installation.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
fn fixture() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "", json!({"name":"host","version":"1.0.0"}));
    d
}
fn write(root: &Path, path: &str, manifest: Value) {
    let dir = root.join(path);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
}
fn cmd(root: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_mod"));
    c.current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_offline", "true");
    c
}
fn invoke(root: &Path, args: &[&str], ok: bool) -> Output {
    let out = cmd(root).args(args).output().unwrap();
    assert_eq!(out.status.success(), ok, "{args:?} {out:?}");
    out
}
#[test]
fn completion() {
    let d = fixture();
    for name in ["foo", "bar"] {
        write(
            d.path(),
            &format!("node_modules/{name}"),
            json!({"name":name,"version":"1.0.0"}),
        );
    }
    for command in ["explore", "explain", "rebuild"] {
        let line = format!("mod {command} ");
        let o = cmd(d.path())
            .env("COMP_LINE", &line)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", d.path().join("global"))
            .env_remove("PREFIX")
            .env("COMP_CWORD", "2")
            .env("COMP_POINT", line.len().to_string())
            .args(["completion", "--", "mod", command, ""])
            .output()
            .unwrap();
        assert!(o.status.success(), "{o:?}");
        assert_eq!(
            String::from_utf8(o.stdout)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            ["bar", "foo"],
            "{command}"
        );
    }
}
#[test]
fn unmatched_specs() {
    let d = fixture();
    let usage = invoke(d.path(), &["explain"], false);
    assert!(String::from_utf8_lossy(&usage.stderr).contains("EUSAGE"));
    for terms in [
        vec!["foo@1.2.3", "node_modules/baz"],
        vec![" not a valid package name @1.2.3"],
        vec!["asdf/foo/bar", "quux@1.x"],
    ] {
        let mut args = vec!["explain"];
        args.extend(&terms);
        let out = invoke(d.path(), &args, false);
        let message = String::from_utf8(out.stderr).unwrap();
        assert!(
            message.contains(&format!(
                "No dependencies found matching {}",
                terms.join(", ")
            )),
            "{message}"
        );
    }
}
#[test]
fn workspaces() {
    let d = fixture();
    let root = d.path();
    write(
        root,
        "",
        json!({"name":"workspaces-project","version":"1.0.0","workspaces":["packages/*"],"dependencies":{"abbrev":"^1.0.0"}}),
    );
    for (name, version, deps) in [
        ("abbrev", "1.0.0", json!({})),
        ("once", "1.0.0", json!({"wrappy":"2.0.0"})),
        ("wrappy", "2.0.0", json!({})),
    ] {
        write(
            root,
            &format!("node_modules/{name}"),
            json!({"name":name,"version":version,"dependencies":deps}),
        );
    }
    for (name, deps) in [
        ("a", json!({"once":"1.0.0"})),
        ("b", json!({"abbrev":"^1.0.0"})),
        ("c", json!({})),
    ] {
        write(
            root,
            &format!("packages/{name}"),
            json!({"name":name,"version":"1.0.0","dependencies":deps}),
        );
        let link = root.join("node_modules").join(name);
        #[cfg(unix)]
        std::os::unix::fs::symlink(format!("../packages/{name}"), link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(format!("..\\packages\\{name}"), link).unwrap();
    }
    for (dep, version) in [("wrappy", "2.0.0"), ("abbrev", "1.0.0")] {
        let out = invoke(root, &["explain", "--workspaces", dep], true);
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).lines().next().unwrap(),
            format!("{dep}@{version}")
        );
    }
    for (selection, name) in [("--workspace=a", "abbrev"), ("--no-workspaces", "once")] {
        let o = invoke(root, &["explain", selection, name], false);
        assert!(
            String::from_utf8_lossy(&o.stderr)
                .contains(&format!("No dependencies found matching {name}"))
        );
    }
}
#[test]
fn explore_interactive() {
    let d = fixture();
    let dir = d.path().join("node_modules/pkg");
    write(
        d.path(),
        "node_modules/pkg",
        json!({"name":"pkg","version":"1.0.0"}),
    );
    for code in [0, 99] {
        fs::write(
            dir.join("shell-command.cjs"),
            format!("require('fs').writeFileSync('shell-marker','{code}');process.exit({code})"),
        )
        .unwrap();
        let o = invoke(
            d.path(),
            &["explore", "pkg", "--shell=node shell-command.cjs"],
            code == 0,
        );
        assert_eq!(o.status.code(), Some(code));
        assert_eq!(
            fs::read_to_string(dir.join("shell-marker")).unwrap(),
            code.to_string()
        );
        let text = String::from_utf8(o.stdout)
            .unwrap()
            .replace("\r\n", "\n")
            .replace('\\', "/");
        assert!(
            text.contains("Exploring ")
                && text.contains("/node_modules/pkg\nType 'exit' or ^D when finished"),
            "{text}"
        );
    }
}
fn canvas(root: &Path, allowed: bool, integrity: bool) {
    let mut pkg = json!({"name":"host","version":"1.0.0","dependencies":{"canvas":"1.0.0"}});
    if allowed {
        pkg["allowScripts"] = json!({"canvas":true})
    }
    write(root, "", pkg);
    write(
        root,
        "node_modules/canvas",
        json!({"name":"canvas","version":"1.0.0","scripts":{"install":"echo install > ran"}}),
    );
    let mut lock = json!({"name":"host","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{"":{"name":"host","version":"1.0.0","dependencies":{"canvas":"1.0.0"}},"node_modules/canvas":{"version":"1.0.0","resolved":"https://registry.npmjs.org/canvas/-/canvas-1.0.0.tgz","hasInstallScript":true}}});
    if integrity {
        lock["packages"]["node_modules/canvas"]["integrity"]="sha512-ul0uz6ZnJOH6/kc0iTOUZKhu9LXGlxitlHMfMRstYFeKgxNLM5OvmCiu+D3F7bGRJqiu2lUlPDHsGQnL/Uj2bw==".into();
    }
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
}
#[test]
fn blocked_and_allowed() {
    // The pinned upstream fixture authorizes an exact direct registry
    // dependency without integrity. A range in the lock is not an exact pin.
    for (approved, integrity, exact) in [
        (false, true, true),
        (false, false, true),
        (true, false, false),
        (true, false, true),
        (true, true, true),
    ] {
        let d = fixture();
        canvas(d.path(), approved, integrity);
        if !exact {
            let file = d.path().join("package-lock.json");
            let mut lock: serde_json::Value =
                serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            lock["packages"][""]["dependencies"]["canvas"] = "^1.0.0".into();
            fs::write(file, lock.to_string()).unwrap();
        }
        let allowed = approved && (integrity || exact);
        for args in [vec!["rebuild"], vec!["rebuild", "canvas"]] {
            let path = d.path().join("node_modules/canvas/ran");
            let o = invoke(d.path(), &args, true);
            assert_eq!(path.exists(), allowed);
            if allowed {
                assert!(o.stderr.is_empty(), "{o:?}");
                fs::remove_file(path).unwrap();
            } else {
                assert!(
                    String::from_utf8_lossy(&o.stderr).contains(
                        "install scripts blocked because they are not covered by allowScripts"
                    ),
                    "{o:?}"
                );
            }
        }
    }
}
#[test]
fn bundled_dependency_never_targeted() {
    let d = fixture();
    let root = d.path();
    let loc = "node_modules/parent/node_modules/bcrypt";
    write(
        root,
        "",
        json!({"name":"host","version":"1.0.0","dependencies":{"parent":"1.0.0"}}),
    );
    write(
        root,
        "node_modules/parent",
        json!({"name":"parent","version":"1.0.0","bundleDependencies":["bcrypt"],"dependencies":{"bcrypt":"1.0.0"}}),
    );
    write(
        root,
        loc,
        json!({"name":"bcrypt","version":"1.0.0","bin":"index.js","scripts":{"install":"echo install > ran"}}),
    );
    fs::write(root.join(loc).join("index.js"), "").unwrap();
    for args in [
        vec!["rebuild", "bcrypt"],
        vec!["rebuild", "--dangerously-allow-all-scripts", "bcrypt"],
    ] {
        let o = invoke(root, &args, true);
        assert!(o.stderr.is_empty(), "{o:?}");
        assert!(!root.join(loc).join("ran").exists());
        assert!(
            !root
                .join("node_modules/parent/node_modules/.bin/bcrypt")
                .exists()
        );
    }
}

#[test]
fn isolated_global_prefix() {
    let d = fixture();
    let prefix = d.path().join("isolated");
    let root = if cfg!(windows) {
        prefix.clone()
    } else {
        prefix.join("lib")
    };
    write(
        &root,
        "node_modules/a",
        json!({"name":"a","version":"1.0.0","bin":"index.js"}),
    );
    fs::write(
        root.join("node_modules/a/index.js"),
        "#!/usr/bin/env node\n",
    )
    .unwrap();
    write(
        &root,
        "node_modules/canvas",
        json!({"name":"canvas","version":"1.0.0","scripts":{"install":"echo install > ran"}}),
    );
    fs::write(
        d.path().join(".npmrc"),
        "dangerously-allow-all-scripts=true\n",
    )
    .unwrap();
    let out = invoke(
        d.path(),
        &["rebuild", "--global", "--prefix", prefix.to_str().unwrap()],
        true,
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "rebuilt dependencies successfully"
    );
    // npm/cli workspaces/arborist/test/arborist/rebuild.js:439 checks
    // the global top path. The local .bin directory is for nested packages.
    let executable = prefix.join(if cfg!(windows) { "a.cmd" } else { "bin/a" });
    assert!(executable.is_file());
    assert!(!root.join("node_modules/.bin/a").exists());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("install scripts blocked because they are not covered by allowScripts")
            && err.contains("mod config set allow-scripts=canvas")
            && !err.contains("approve-scripts"),
        "{err}"
    );
    assert!(!root.join("node_modules/canvas/ran").exists());
    assert!(!d.path().join("node_modules").exists());
}

#[test]
fn extraneous_rebuild() {
    let d = fixture();
    let root = d.path();
    write(
        root,
        "node_modules/canvas",
        json!({"name":"canvas","version":"1.0.0","scripts":{"install":"echo install > ran"}}),
    );
    for selected in [false, true] {
        let mut args = vec!["rebuild"];
        if selected {
            args.push("canvas")
        }
        let o = invoke(root, &args, true);
        assert!(
            String::from_utf8_lossy(&o.stderr)
                .contains("install scripts blocked because they are not covered by allowScripts")
        );
        args.push("--strict-allow-scripts");
        let o = invoke(root, &args, false);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(
            err.contains("ESTRICTALLOWSCRIPTS") && err.contains("canvas@1.0.0"),
            "{err}"
        );
        assert!(!root.join("node_modules/canvas/ran").exists());
    }
}

#[test]
fn all_bins_after_explicitly_allowed_build() {
    let d = fixture();
    let root = d.path();
    let names = ["a", "b"];
    for name in names {
        write(
            root,
            &format!("node_modules/{name}"),
            json!({"name":name,"version":"1.0.0","bin":"cwd","scripts":{"preinstall":"echo installed > cwd"}}),
        );
        assert!(!root.join(format!("node_modules/{name}/cwd")).exists());
        assert!(!root.join(format!("node_modules/.bin/{name}")).exists());
    }
    let default = invoke(root, &["rebuild"], true);
    assert_eq!(
        String::from_utf8_lossy(&default.stdout).trim(),
        "rebuilt dependencies successfully"
    );
    for name in names {
        assert!(!root.join(format!("node_modules/{name}/cwd")).exists());
    }
    let o = invoke(root, &["rebuild", "--dangerously-allow-all-scripts"], true);
    assert_eq!(
        String::from_utf8_lossy(&o.stdout).trim(),
        "rebuilt dependencies successfully"
    );
    for name in names {
        assert!(root.join(format!("node_modules/{name}/cwd")).is_file());
        assert!(root.join(format!("node_modules/.bin/{name}")).is_file());
    }
}
