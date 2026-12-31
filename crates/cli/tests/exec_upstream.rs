//! npm/cli test/lib/commands/exec.js. Use a disposable, pre-populated registry cache.
use serde_json::json;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(root: &Path, args: &[&str], ok: bool) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .env("npm_config_offline", "true")
        .env("npm_config_registry", "https://registry.invalid/")
        .env("npm_config_cache", root.join("cache"))
        .env("HOME", root)
        .env("USERPROFILE", root)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?}: {out:?}");
    out
}

fn cache(root: &Path, url: &str, data: &[u8]) -> String {
    let path = root.join("cache/_cacache");
    let sri = modpkg_ssri::from_data(data, "sha512").unwrap();
    let digest = modpkg_ssri::Integrity::parse(&sri.to_string()).unwrap();
    modpkg_cacache::write(&path, &digest, data).unwrap();
    modpkg_cacache::entry_index::record(&path, url, &digest, data.len()).unwrap();
    digest.to_string()
}

fn fixture(name: &str) -> tempfile::TempDir {
    fixture_at(name, None)
}

fn fixture_at(name: &str, published: Option<&str>) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"host","version":"1.0.0","workspaces":["workspace-a"]}"#,
    )
    .unwrap();
    fs::create_dir(root.join("workspace-a")).unwrap();
    fs::write(
        root.join("workspace-a/package.json"),
        r#"{"name":"workspace-a","version":"1.0.0"}"#,
    )
    .unwrap();
    let src = root.join("source");
    fs::create_dir(&src).unwrap();
    let mut pkg = json!({"name":name,"version":"1.0.0","bin":{"npx-test":"index.js"},"scripts":{"postinstall":"node hook.js"}});
    fs::write(src.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        src.join("hook.js"),
        "require('fs').writeFileSync('ran','yes')",
    )
    .unwrap();
    fs::write(
        src.join("index.js"),
        r#"#!/usr/bin/env node
const fs = require('fs')
const ran = fs.existsSync(require('path').join(__dirname, 'ran'))
fs.writeFileSync('npm-exec-test-success',JSON.stringify([ran,...process.argv.slice(2)]))
"#,
    )
    .unwrap();
    let tgz = modpkg_libnpmpack::Package::load(&src)
        .unwrap()
        .archive(
            &modpkg_libnpmpack::Options {
                dry_run: true,
                destination: src.clone(),
                ignore_scripts: true,
                foreground: false,
                workspace_prefix: None,
                global_ignore_file: None,
            },
            &[],
        )
        .unwrap();
    let url = format!("https://registry.invalid/{name}/-/{name}-1.0.0.tgz");
    let sri = cache(root, &url, &tgz.data);
    pkg["dist"] = json!({"tarball":url,"integrity":sri});
    let mut packument =
        json!({"name":name,"dist-tags":{"latest":"1.0.0","next":"1.0.0"},"versions":{"1.0.0":pkg}});
    if let Some(date) = published {
        packument["time"] = json!({"1.0.0":date});
    }
    cache(
        root,
        &format!("https://registry.invalid/{}", name.replace('/', "%2f")),
        packument.to_string().as_bytes(),
    );
    tmp
}

#[test]
fn exact_exec_respects_cli_before_in_both_forms_and_rejects_invalid_cutoffs() {
    let published = "2025-11-01T00:00:00Z";
    for (options, expected) in [
        (vec!["--before=2025-11-01T00:00:00Z"], "ok"),
        (vec!["--before", "2025-11-02T00:00:00Z"], "ok"),
        (vec!["--before=2025-10-31T23:59:59Z"], "ETARGET"),
        (vec!["--before", "2025-10-31T23:59:59Z"], "ETARGET"),
        // Keep a malformed CLI cutoff distinct from "no cutoff".
        (vec!["--before=not-a-timestamp"], "EUSAGE"),
    ] {
        let tmp = fixture_at("demo", Some(published));
        let root = tmp.path();
        let mut args = vec!["exec", "--yes", "--ignore-scripts"];
        args.extend(options);
        args.extend(["--package=demo@1.0.0", "--call", "npx-test"]);
        let out = run(root, &args, expected == "ok");
        let marker = root.join("npm-exec-test-success");
        if expected == "ok" {
            assert_eq!(fs::read_to_string(marker).unwrap(), "[false]");
        } else {
            let stderr = String::from_utf8(out.stderr).unwrap();
            assert!(stderr.contains(expected), "{stderr}");
            assert!(!marker.exists());
        }
    }
}

#[test]
fn invalid_call_and_missing_package() {
    let tmp = tempfile::tempdir().unwrap();
    let out = run(tmp.path(), &["exec", "--call", "foo", "bar"], false);
    assert!(String::from_utf8(out.stderr).unwrap().contains("EUSAGE"));
    // Cancellation follows manifest lookup. A cold cache fails earlier.
    let tmp = fixture("demo");
    let out = run(tmp.path(), &["exec", "--no-install", "demo"], false);
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("npx canceled due to missing packages and no YES option: ")
    );
    assert!(!tmp.path().join("node_modules").exists());
}

// npm/cli@7acc3775 workspaces/libnpmexec/lib/index.js missingFromTree.
#[test]
fn offline_exec_reports_missing_registry_metadata_before_install_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (options, path) in [
        (&["--", "missing-tool"][..], "missing-tool"),
        (&["--no-install", "@npmcli/npx-test"], "@npmcli%2fnpx-test"),
        (&["--yes", "--", "missing-tool@^1"], "missing-tool"),
        (
            &["--package=@org/cli", "--call", "echo invoked > marker"],
            "@org%2fcli",
        ),
    ] {
        let mut args = vec!["exec", "--offline", "--silent", "--json"];
        args.extend_from_slice(options);
        let out = run(root, &args, false);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let summary = format!(
            "request to https://registry.invalid/{path} failed: cache mode is 'only-if-cached' but no cached response is available."
        );
        assert_eq!(
            report,
            json!({"error":{"code":"ENOTCACHED","summary":summary,"detail":""}})
        );
    }
    for entry in ["marker", "node_modules", "cache/_npx", "package-lock.json"] {
        assert!(!root.join(entry).exists(), "{entry}");
    }
}

#[test]
fn registry_dry_run_prefix_workspace() {
    let t = fixture("demo");
    let root = t.path();
    for (args, target) in [
        (vec!["--dry-run"], root.to_owned()),
        // The upstream --prefix mock sets globalPrefix = localPrefix
        // without changing the invocation directory.
        (vec!["--prefix", "."], root.to_owned()),
        (vec!["--prefix", "workspace-a"], root.to_owned()),
        (vec!["-w", "workspace-a"], root.join("workspace-a")),
    ] {
        let mut cmd = vec!["exec", "--yes"];
        cmd.extend(args);
        cmd.push("demo");
        run(root, &cmd, true);
        let path = target.join("npm-exec-test-success");
        assert_eq!(fs::read_to_string(&path).unwrap(), "[false]");
        fs::remove_file(path).unwrap();
        assert!(!root.join("workspace-a/npm-exec-test-success").exists());
        assert!(!root.join("workspace-a/node_modules").exists());
        assert!(!target.join("node_modules").exists());
    }
}
#[test]
fn registry_initializer_with_explicit_yes() {
    let t = fixture("create-something");
    let root = t.path();
    run(root, &["init", "something@next"], false);
    assert!(!root.join("npm-exec-test-success").exists());
    run(
        root,
        &["init", "--yes", "something@next", "--", "foo", "--flag"],
        true,
    );
    assert_eq!(
        fs::read_to_string(root.join("npm-exec-test-success")).unwrap(),
        r#"[false,"foo","--flag"]"#
    );
}
#[test]
fn registry_policy_only_from_configuration() {
    let t = fixture("canvas");
    let root = t.path();
    for (manifest, rc, ran) in [
        (json!({}), "allow-scripts=canvas", true),
        (json!({"allowScripts":{"canvas":true}}), "", false),
        (
            json!({"allowScripts":{"sharp":true}}),
            "allow-scripts=canvas",
            true,
        ),
        (
            json!({"allowScripts":{"canvas":true}}),
            "allow-scripts=sharp",
            false,
        ),
        (
            json!({}),
            "allow-scripts=canvas\nignore-scripts=true",
            false,
        ),
    ] {
        fs::write(root.join("package.json"), manifest.to_string()).unwrap();
        fs::write(root.join(".npmrc"), rc).unwrap();
        run(root, &["exec", "--yes", "canvas"], true);
        assert_eq!(
            fs::read_to_string(root.join("npm-exec-test-success")).unwrap(),
            format!("[{ran}]"),
            "{rc}"
        );
    }
}
#[test]
fn shell_keyword_bin() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"@npmcli/npx-package-test","bin":{"select":"index.js"}}"#,
    )
    .unwrap();
    fs::write(root.join("index.js"),"#!/usr/bin/env node\nrequire('fs').writeFileSync('npm-exec-test-success',String(process.argv.length))").unwrap();
    run(root, &["exec", "select"], true);
    assert_eq!(
        fs::read_to_string(root.join("npm-exec-test-success")).unwrap(),
        "2"
    );
}
#[test]
fn workspace_bin_shadows_root_and_dependency() {
    let t = fixture("demo");
    let root = t.path();
    for (dir, marker) in [
        (root.to_owned(), "root"),
        (root.join("workspace-a"), "workspace"),
    ] {
        let mut pkg: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("package.json")).unwrap()).unwrap();
        pkg["bin"] = json!({"npx-test":"index.js"});
        pkg["dependencies"] = json!({"demo":"1.0.0"});
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        fs::write(
            dir.join("index.js"),
            format!("#!/usr/bin/env node\nrequire('fs').writeFileSync('winner','{marker}')"),
        )
        .unwrap();
    }
    run(
        root,
        &["install", "--offline", "--ignore-scripts", "--no-audit"],
        true,
    );
    run(root, &["exec", "-w", "workspace-a", "npx-test"], true);
    assert_eq!(
        fs::read_to_string(root.join("workspace-a/winner")).unwrap(),
        "workspace"
    );
}

// Replace the mocked codeload archive with a pinned, synthetic local Git object.
#[test]
fn pinned_git_exec_requires_permission() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let dir = root.join("repo");
    fs::create_dir(&dir).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", root.join("empty"))
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "--quiet", "--template=", "-b", "main"]);
    fs::write(
        dir.join("package.json"),
        r#"{"name":"tool","version":"1.0.0","bin":{"test-bin":"index.js"}}"#,
    )
    .unwrap();
    fs::write(
        dir.join("index.js"),
        "#!/usr/bin/env node\nrequire('fs').writeFileSync('npm-exec-test-success','yes')",
    )
    .unwrap();
    git(&["add", "--", "package.json", "index.js"]);
    git(&["commit", "-m", "fixture"]);
    let spec = format!(
        "git+{}#{}",
        url::Url::from_directory_path(&dir).unwrap(),
        git(&["rev-parse", "HEAD"])
    );
    let out = run(root, &["exec", "--yes", &spec], false);
    assert!(String::from_utf8(out.stderr).unwrap().contains("EALLOWGIT"));
    run(
        root,
        &["exec", "--yes=false", "--allow-git=all", &spec],
        false,
    );
    assert!(!root.join("npm-exec-test-success").exists());
    run(root, &["exec", "--yes", "--allow-git", "all", &spec], true);
    assert!(root.join("npm-exec-test-success").is_file());
    assert!(!root.join("node_modules").exists());
}

#[test]
fn workspace_init_reifies_with_root_script_policy() {
    let tmp = fixture("native");
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"host","allowScripts":{"native":true},"dependencies":{"native":"1.0.0"}}"#,
    )
    .unwrap();
    run(
        root,
        &[
            "init",
            "-y",
            "--include-workspace-root",
            "--strict-allow-scripts",
            "-w",
            "packages/a",
        ],
        true,
    );
    assert_eq!(
        fs::read_to_string(root.join("node_modules/native/ran")).unwrap(),
        "yes"
    );
    assert!(root.join("node_modules/a/package.json").is_file());
}

#[test]
fn exec_script_approval_flags() {
    let t = fixture("canvas");
    let root = t.path();
    let out = run(
        root,
        &["exec", "-y", "--strict-allow-scripts", "canvas"],
        false,
    );
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("ESTRICTALLOWSCRIPTS")
    );
    assert!(!root.join("npm-exec-test-success").exists());
    for (args, ran) in [
        (vec!["--allow-scripts", "canvas@1.0.0"], true),
        (vec!["--allow-scripts=canvas@2.0.0"], false),
        (vec!["--allow-scripts=canvas", "--ignore-scripts"], false),
    ] {
        let mut cmd = vec!["exec", "--yes"];
        cmd.extend(args);
        cmd.push("canvas");
        run(root, &cmd, true);
        let path = root.join("cache/_npx/ccea74b6ff49e91f/package.json");
        let cached: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert!(cached.get("allowScripts").is_none());
        assert_eq!(
            fs::read_to_string(root.join("npm-exec-test-success")).unwrap(),
            format!("[{ran}]")
        );
    }
}

#[test]
fn warm_exec_rechecks_scripts_and_cached_files() {
    let t = fixture("canvas");
    let root = t.path();
    let marker = root.join("npm-exec-test-success");
    let install = root.join("cache/_npx/ccea74b6ff49e91f");
    let module = install.join("node_modules/canvas");
    let executable = module.join("index.js");
    let args = ["exec", "--yes", "--offline", "canvas"];
    run(root, &args, true);
    let original = fs::read(&executable).unwrap();
    assert_eq!(fs::read_to_string(&marker).unwrap(), "[false]");
    fs::remove_file(&marker).unwrap();
    let metadata: serde_json::Value =
        serde_json::from_slice(&fs::read(install.join("package.json")).unwrap()).unwrap();
    assert_eq!(metadata["_npx"]["packages"], json!(["canvas"]));
    assert!(!install.join("concurrency.lock").exists());
    fs::write(&executable, "invalid cached executable").unwrap();
    let denied = run(
        root,
        &["exec", "--yes", "--strict-allow-scripts", "canvas"],
        false,
    );
    assert!(String::from_utf8_lossy(&denied.stderr).contains("ESTRICTALLOWSCRIPTS"));
    assert!(!marker.exists());
    run(root, &args, true);
    assert_eq!(fs::read(&executable).unwrap(), original);
    assert_eq!(fs::read_to_string(marker).unwrap(), "[false]");
    assert!(!install.join("concurrency.lock").exists());
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package-lock.json").exists());
}

#[test]
fn recursive_exec_never_waits_for_parent_lease() {
    let fixture = fixture("canvas");
    let root = fixture.path();
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["exec", "--offline", "--yes", "canvas"])
        .env("npm_config_registry", "https://registry.invalid/")
        .env("npm_config_cache", root.join("cache"))
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("MODPKG_EXEC_LOCK_ccea74b6ff49e91f", "1")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("ELOCKED"));
    assert!(!root.join("npm-exec-test-success").exists());
    assert!(!root.join("cache/_npx").exists());
}

#[test]
fn linked_workspace_dependency_bin_runs_in_selected_workspace() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for (dir, pkg) in [
        (
            "",
            json!({"name":"@npmcli/npx-workspace-root-test","workspaces":["workspace-a","tool"]}),
        ),
        (
            "workspace-a",
            json!({"name":"workspace-a","dependencies":{"tool":"*"}}),
        ),
        (
            "tool",
            json!({"name":"tool","version":"1.0.0","bin":{"npx-test":"index.js"}}),
        ),
    ] {
        fs::create_dir_all(root.join(dir)).unwrap();
        fs::write(root.join(dir).join("package.json"), pkg.to_string()).unwrap();
    }
    fs::write(
        root.join("tool/index.js"),
        "#!/usr/bin/env node\nrequire('fs').writeFileSync('npm-exec-test-success', '')\n",
    )
    .unwrap();
    run(root, &["install", "--install-strategy=linked"], true);
    run(
        root,
        &["exec", "--workspace=workspace-a", "--", "npx-test"],
        true,
    );
    assert!(root.join("workspace-a/npm-exec-test-success").is_file());
    assert!(!root.join("npm-exec-test-success").exists());
}

#[test]
fn isolated_cache_saves_and_reuses_scoped_package() {
    let t = fixture("@npmcli/create-index");
    let root = t.path();
    let project = fs::read(root.join("package.json")).unwrap();
    let install = root.join("cache/_npx/e7ce50d8d2d8ec11");
    let executable = install.join("node_modules/@npmcli/create-index/index.js");
    #[cfg(unix)]
    let mut original = None;
    let output = root.join("npm-exec-test-success");
    for flag in ["--no-save", "--package-lock-only"] {
        assert!(!output.exists());
        run(root, &["exec", "--yes", flag, "@npmcli/create-index"], true);
        assert_eq!(fs::read_to_string(&output).unwrap(), "[false]");
        fs::remove_file(&output).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(install.join("package.json")).unwrap()).unwrap();
        assert_eq!(saved["_npx"]["packages"], json!(["@npmcli/create-index"]));
        assert_eq!(fs::read(root.join("package.json")).unwrap(), project);
        assert!(!root.join("node_modules").exists());
        assert!(executable.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let file = fs::File::open(&executable).unwrap();
            if let Some(first) = original.replace(file) {
                assert_eq!(
                    first.metadata().unwrap().ino(),
                    fs::metadata(&executable).unwrap().ino()
                );
            }
        }
    }
}

#[test]
fn local_latest_requires_matching_registry_source() {
    let t = fixture("@npmcli/create-index");
    let root = t.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"host","dependencies":{"@npmcli/create-index":"1.0.0"}}"#,
    )
    .unwrap();
    run(
        root,
        &["install", "--offline", "--ignore-scripts", "--no-audit"],
        true,
    );
    let installed = root.join("node_modules/@npmcli/create-index/index.js");
    fs::write(&installed,"#!/usr/bin/env node\nrequire('fs').writeFileSync('local-result',JSON.stringify(process.argv.slice(2)))\n").unwrap();
    let args = [
        "exec",
        "--offline",
        "--no-install",
        "--package=@npmcli/create-index@latest",
        "--call",
        "npx-test resfile",
    ];
    run(root, &args, true);
    let result = root.join("local-result");
    assert_eq!(fs::read_to_string(&result).unwrap(), r#"["resfile"]"#);
    fs::remove_file(&result).unwrap();
    let hidden = root.join("node_modules/.package-lock.json");
    let mut lock: serde_json::Value = serde_json::from_slice(&fs::read(&hidden).unwrap()).unwrap();
    lock["packages"]["node_modules/@npmcli/create-index"]["resolved"] =
        json!("https://registry.invalid/different.tgz");
    fs::write(hidden, lock.to_string()).unwrap();
    let out = run(root, &args, false);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("npx canceled"),
        "{out:?}"
    );
    assert!(!result.exists());
    assert!(!root.join("cache/_npx").exists());
}

#[test]
fn registry_exec_defaults_to_invocation_directory() {
    let t = fixture("@npmcli/create-index");
    let root = t.path();
    let work = root.join("work");
    fs::create_dir(&work).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(&work)
        .args(["exec", "--yes", "@npmcli/create-index"])
        .env("npm_config_offline", "true")
        .env("npm_config_registry", "https://registry.invalid/")
        .env("npm_config_cache", root.join("cache"))
        .env("HOME", root)
        .env("USERPROFILE", root)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        fs::read_to_string(work.join("npm-exec-test-success")).unwrap(),
        "[false]"
    );
    assert!(!root.join("npm-exec-test-success").exists());
}

#[test]
fn offline_metadata_miss_precedes_install_approval() {
    for args in [
        vec!["missing-bin@1.0.0"],
        vec!["--no", "missing-bin"],
        vec!["--yes", "missing-bin"],
        vec!["--package=missing-bin", "--call", "echo unexpected"],
        vec!["@demo/nonexistent"],
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut command = vec!["exec", "--silent", "--json"];
        command.extend_from_slice(&args);
        let result = run(dir.path(), &command, false);
        let name = if args[0].starts_with('@') {
            "@demo%2fnonexistent"
        } else {
            "missing-bin"
        };
        let summary = format!(
            "request to https://registry.invalid/{name} failed: cache mode is 'only-if-cached' but no cached response is available."
        );
        assert_eq!(result.status.code(), Some(1));
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap(),
            json!({"error":{"code":"ENOTCACHED","summary":summary,"detail":""}}),
            "{args:?}"
        );
        assert!(!dir.path().join("node_modules").exists());
    }
}
