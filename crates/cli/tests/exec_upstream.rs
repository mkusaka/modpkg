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
    fixture_with_bin(name, json!({"npx-test":"index.js"}))
}

fn fixture_with_bin(name: &str, bin: serde_json::Value) -> tempfile::TempDir {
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
    let mut pkg =
        json!({"name":name,"version":"1.0.0","bin":bin,"scripts":{"postinstall":"node hook.js"}});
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
    let packument =
        json!({"name":name,"dist-tags":{"latest":"1.0.0","next":"1.0.0"},"versions":{"1.0.0":pkg}});
    cache(
        root,
        &format!("https://registry.invalid/{}", name.replace('/', "%2f")),
        packument.to_string().as_bytes(),
    );
    tmp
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
    // npm/cli 7acc3775 exec.js passes flatOptions to libnpmexec.
    // nopt still parses strictness after the binary until a literal --.
    let late = ["exec", "-y", "canvas", "--strict-allow-scripts", "true"];
    let rejected = run(root, &late, false);
    let err = String::from_utf8_lossy(&rejected.stderr);
    assert!(err.contains("ESTRICTALLOWSCRIPTS"), "{err}");
    assert!(!root.join("npm-exec-test-success").exists());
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

// npm/cli 7acc3775 workspaces/libnpmexec/lib/index.js builds the JSON
// cancellation list from manifest ids after resolving missing packages.
#[test]
fn offline_exec_no_reports_resolved_ids_before_running_the_command() {
    let tmp = fixture("demo");
    let root = tmp.path();
    let args = [
        "exec",
        "--no",
        "--package=demo@1",
        "--package=demo@next",
        "--call",
        "echo invoked > marker",
    ];
    let out = run(root, &args, false);
    let err = String::from_utf8_lossy(&out.stderr);
    let ids = r#"["demo@1.0.0","demo@1.0.0"]"#;
    assert!(err.contains(ids), "{err}");
    let out = run(root, &["exec", "--no-install", "demo@1"], false);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(r#"["demo@1.0.0"]"#), "{err}");
    let out = run(root, &["exec", "--no", "--package=demo@2"], false);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("ETARGET"), "{err}");
    assert!(!err.contains("npx canceled"), "{err}");
    for entry in ["marker", "node_modules", "cache/_npx", "package-lock.json"] {
        assert!(!root.join(entry).exists(), "{entry}");
    }
}

// npm/cli 7acc3775 workspaces/libnpmexec/lib/index.js chooses an implicit
// command with getBinFromManifest before the approval check.
#[test]
fn offline_exec_checks_implicit_bins_before_cancellation() {
    for bin in [json!({}), json!({"one":"a.js","two":"b.js"})] {
        let tmp = fixture_with_bin("demo", bin);
        let root = tmp.path();
        for flag in [None, Some("--no"), Some("--no-install")] {
            let mut args = vec!["exec", "--silent", "--json"];
            args.extend(flag);
            args.push("demo@1");
            let out = run(root, &args, false);
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let message = "could not determine executable to run";
            assert_eq!(report, json!({"error":{"summary":message,"detail":""}}));
        }
        let args = ["exec", "--no", "--package=demo", "--call", "echo unused"];
        let out = run(root, &args, false);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("npx canceled"), "{err}");
        assert!(!root.join("cache/_npx").exists());
    }
}

// npm/cli 7acc3775 workspaces/libnpmexec/lib/index.js getManifest uses
// pacote's target package for alias cache misses and cancellation ids.
#[test]
fn offline_exec_resolves_registry_aliases_before_cancellation() {
    let tmp = fixture("@scope/demo");
    let root = tmp.path();
    let missing = "registry.invalid/@scope%2fabsent";
    for (request, expected) in [
        ("alias@npm:@scope/demo@1", r#"["@scope/demo@1.0.0"]"#),
        ("alias@npm:@scope/demo@2", "ETARGET"),
        ("alias@npm:@scope/absent", missing),
    ] {
        let args = ["exec", "--no", "--package", request, "-c", "echo unused"];
        let out = run(root, &args, false);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(expected), "{request}: {err}");
        assert!(!root.join("cache/_npx").exists());
    }
}

// npm/cli 7acc3775 workspaces/libnpmexec/lib/index.js missingFromTree
// uses the installed package before getBinFromManifest and cache lookup.
#[test]
fn ambiguous_local_bins_never_request_a_registry_replacement() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("node_modules/demo");
    fs::create_dir_all(&dir).unwrap();
    let app = json!({"name":"app","dependencies":{"demo":"^1.0.0"}});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    for bin in [json!({}), json!({"one":"a.js","two":"b.js"})] {
        let pkg = json!({"name":"demo","version":"1.1.0","bin":bin});
        let file = dir.join("package.json");
        fs::write(&file, pkg.to_string()).unwrap();
        for answer in ["--no", "--yes"] {
            for name in ["demo", "demo@1"] {
                let out = run(root, &["exec", answer, "--", name], false);
                let err = String::from_utf8_lossy(&out.stderr);
                let message = "could not determine executable to run";
                assert!(err.contains(message), "{err}");
            }
        }
        let out = run(root, &["exec", "--no", "--", "demo@2"], false);
        assert!(String::from_utf8_lossy(&out.stderr).contains("ENOTCACHED"));
        assert_eq!(fs::read_to_string(&file).unwrap(), pkg.to_string());
        assert!(!root.join("cache/_npx").exists());
    }
}

// npm/cli 7acc3775 lib/commands/init.js execCreate invokes libnpmexec
// after translating the initializer into a registry request.
#[test]
fn offline_initializer_checks_the_translated_manifest_before_approval() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (name, option, key) in [
        ("missing", None, "create-missing"),
        ("@scope", Some("--no"), "@scope%2fcreate"),
        ("@scope/tool@1", Some("--yes"), "@scope%2fcreate-tool"),
    ] {
        let mut args = vec!["init", "--offline", "--json", "--silent"];
        args.extend(option);
        args.push(name);
        let out = run(root, &args, false);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let summary = format!(
            "request to https://registry.invalid/{key} failed: cache mode is 'only-if-cached' but no cached response is available."
        );
        let error = json!({"code":"ENOTCACHED","summary":summary,"detail":""});
        assert_eq!(report["error"], error, "{args:?}");
    }
    let paths = [
        "package.json",
        "package-lock.json",
        "node_modules",
        "cache/_npx",
    ];
    for entry in paths {
        assert!(!root.join(entry).exists(), "{entry}");
    }
}

#[test]
fn offline_initializer_refusal_reports_the_resolved_creator() {
    let tmp = fixture("create-demo");
    let root = tmp.path();
    let args = ["init", "--no", "--json", "--silent", "demo@1"];
    let out = run(root, &args, false);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let ids = r#"["create-demo@1.0.0"]"#;
    let summary = format!("npx canceled due to missing packages and no YES option: {ids}");
    assert_eq!(report["error"]["summary"], summary);
    assert!(!root.join("npm-exec-test-success").exists());
    assert!(!root.join("node_modules").exists());
}

// npm/cli 7acc3775 lib/commands/init.js execCreate passes the translated
// package to libnpmexec. The initializer and direct exec share the same
// verified cache entry and never save dependencies in the user's project.
#[test]
fn registry_initializer_uses_the_translated_command_cache() {
    let tmp = fixture("create-demo");
    let root = tmp.path();
    let original = fs::read(root.join("package.json")).unwrap();
    let install = root.join("cache/_npx/0f988b02c716464a");
    let result = root.join("npm-exec-test-success");
    let bin = install.join("node_modules/create-demo/index.js");
    #[cfg(unix)]
    let mut first = None;
    for (command, request) in [("init", "demo@next"), ("exec", "create-demo@next")] {
        let args = [command, "--yes", "--ignore-scripts", request, "--", command];
        run(root, &args, true);
        let output = fs::read_to_string(&result).unwrap();
        assert_eq!(output, format!(r#"[false,"{command}"]"#));
        fs::remove_file(&result).unwrap();
        let bytes = fs::read(install.join("package.json")).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(saved["_npx"]["packages"], json!(["create-demo@next"]));
        assert_eq!(saved["dependencies"]["create-demo"], "^1.0.0");
        assert!(bin.is_file());
        assert!(!install.join("concurrency.lock").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if let Some(old) = first.replace(fs::File::open(&bin).unwrap()) {
                let prior = old.metadata().unwrap().ino();
                assert_eq!(prior, fs::metadata(&bin).unwrap().ino());
            }
        }
        assert_eq!(fs::read(root.join("package.json")).unwrap(), original);
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
    }
}

// libnpmexec getBinFromManifest runs before materializing the cache.
#[test]
fn ambiguous_initializer_fails_before_extracting_the_package() {
    let bin = json!({"one":"a.js","two":"b.js"});
    let tmp = fixture_with_bin("create-demo", bin);
    let root = tmp.path();
    let out = run(root, &["init", "--yes", "demo@next"], false);
    let err = String::from_utf8_lossy(&out.stderr);
    let message = "could not determine executable to run";
    assert!(err.contains(message), "{err}");
    assert!(!root.join("cache/_npx").exists());
}

// npm/cli 7acc3775 lib/commands/init.js execCreate and libnpmexec
// missingFromTree reuse a tagged creator only when its source matches.
#[test]
fn init_reuses_a_tagged_local_creator_only_for_the_same_source() {
    let tmp = fixture("create-demo");
    let root = tmp.path();
    let app = json!({"name":"app","dependencies":{"create-demo":"1.0.0"}});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    let install = ["install", "--offline", "--ignore-scripts", "--no-audit"];
    run(root, &install, true);
    let args = ["init", "--no", "demo@next", "--", "local"];
    run(root, &args, true);
    let result = root.join("npm-exec-test-success");
    let output = fs::read_to_string(&result).unwrap();
    assert_eq!(output, r#"[false,"local"]"#);
    fs::remove_file(&result).unwrap();
    let hidden = root.join("node_modules/.package-lock.json");
    let bytes = fs::read(&hidden).unwrap();
    let mut lock: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let package = &mut lock["packages"]["node_modules/create-demo"];
    package["resolved"] = json!("https://registry.invalid/different.tgz");
    fs::write(&hidden, lock.to_string()).unwrap();
    let out = run(root, &args, false);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(r#"["create-demo@1.0.0"]"#), "{err}");
    assert!(!result.exists());
    assert!(!root.join("cache/_npx").exists());
}

// The init path uses the same libnpmexec lease guard as direct exec.
// Never wait on a registry request already held by a parent invocation.
#[test]
fn recursive_initializer_stops_before_creating_the_cache_directory() {
    let tmp = fixture("create-demo");
    let root = tmp.path();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["init", "--offline", "--yes", "demo@next"])
        .env("npm_config_registry", "https://registry.invalid/")
        .env("npm_config_cache", root.join("cache"))
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("MODPKG_EXEC_LOCK_0f988b02c716464a", "1")
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("ELOCKED"));
    assert!(!root.join("npm-exec-test-success").exists());
    assert!(!root.join("cache/_npx").exists());
}

// npm/cli 7acc3775 workspaces/libnpmexec/lib/index.js parses requested
// packages before checking for an offline manifest or asking for consent.
#[test]
fn malformed_exec_requests_precede_cache_and_consent_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cases = [
        ("demo@a b", "EINVALIDTAGNAME"),
        ("bad?@1", "EINVALIDPACKAGENAME"),
        ("demo@unknown://name", "EUNSUPPORTEDPROTOCOL"),
    ];
    for (spec, code) in cases {
        for explicit in [true, false] {
            let mut args = vec!["exec", "--json", "--silent", "--no"];
            if explicit {
                args.extend(["--package", spec, "-c", "echo unexpected > marker"]);
            } else {
                args.extend(["--", spec]);
            }
            let out = run(root, &args, false);
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["error"]["code"], code, "{args:?} {report}");
        }
    }
    let bad_alias = "demo@npm:./dir";
    let args = ["exec", "--no", "--json", "--silent", "--", bad_alias];
    let out = run(root, &args, false);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let summary = "aliases only work for registry deps";
    assert_eq!(report, json!({"error":{"summary":summary,"detail":""}}));
    for entry in ["marker", "cache/_npx", "node_modules", "package-lock.json"] {
        assert!(!root.join(entry).exists(), "{entry}");
    }
}

// npm/cli 7acc3775 workspaces/libnpmexec/lib/index.js missingFromTree
// resolves every request before mkdir(installDir), including with --yes.
#[test]
fn offline_yes_preserves_selection_errors_before_cache_creation() {
    let tmp = fixture("create-demo");
    let root = tmp.path();
    let spec = "create-demo@2";
    let call = "echo unexpected > marker";
    for (cmd, args) in [
        ("exec", vec!["--", spec]),
        ("exec", vec!["--package", spec, "--call", call]),
        ("init", vec!["demo@2"]),
    ] {
        let mut cli = vec![cmd, "--yes", "--json", "--silent"];
        cli.extend(args);
        let out = run(root, &cli, false);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "ETARGET", "{cli:?} {report}");
        assert!(!root.join("cache/_npx").exists());
    }
    let paths = [
        "marker",
        "npm-exec-test-success",
        "node_modules",
        "package-lock.json",
    ];
    for entry in paths {
        assert!(!root.join(entry).exists(), "{entry}");
    }
}

// npm/cli 7acc3775 test/lib/commands/init.js "npm init @scope@spec".
// The translated request is parsed before prompting or creating the cache.
#[test]
fn scoped_initializer_reports_invalid_tags_before_install_consent() {
    let tmp = fixture("@scope/create");
    let root = tmp.path();
    for (name, package) in [("@", "@"), ("@scope@bad tag", "@scope/create@bad tag")] {
        let args = ["init", "--json", "--silent", "--no", name];
        let out = run(root, &args, false);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "EINVALIDTAGNAME", "{report}");
        let message = report["error"]["summary"].as_str().unwrap();
        assert!(message.contains(package), "{message}");
    }
    let args = ["init", "--no", "@scope@next@extra"];
    let out = run(root, &args, false);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(r#"["@scope/create@1.0.0"]"#), "{err}");
    assert!(!root.join("npm-exec-test-success").exists());
    assert!(!root.join("cache/_npx").exists());
}

// npm/cli 7acc3775 test/lib/commands/init.js "npm init git spec" and
// libnpmexec getManifest check the translated creator as a root request.
#[test]
fn hosted_initializer_obeys_git_policy_before_consent() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let summary = r#"Fetching packages of type "git" have been disabled"#;
    let detail = r#"Refusing to fetch "github:npm/create-something""#;
    for spec in ["npm/something", "github:npm/something"] {
        for answer in ["--yes", "--no"] {
            let mut opts = vec!["init", "--json", "--silent", "--allow-git=none"];
            opts.extend([answer, spec]);
            let out = run(root, &opts, false);
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let expected = json!({"code":"EALLOWGIT","summary":summary,"detail":detail});
            assert_eq!(report["error"], expected, "{opts:?}");
        }
    }
    let paths = ["node_modules", "package.json", "package-lock.json"];
    for entry in paths.into_iter().chain(["cache/_npx"]) {
        assert!(!root.join(entry).exists(), "{entry}");
    }
}

// npm/cli 7acc3775 lib/commands/init.js execCreate translates a registry
// name before asking libnpmexec to resolve the resulting creator.
#[test]
fn nameless_initializer_reports_the_registry_error_without_side_effects() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let summary = "Cannot read properties of undefined (reading 'replace')";
    for spec in ["-", "", "^1", "<2"] {
        let args = ["init", "--silent", "--json", "--no", spec];
        let out = run(root, &args, false);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let expected = json!({"error":{"summary":summary,"detail":""}});
        assert_eq!(report, expected, "{args:?}");
    }
    assert!(!root.join("package.json").exists());
    assert!(!root.join("package-lock.json").exists());
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("cache/_npx").exists());
}

// npm/cli 7acc3775 lib/commands/exec.js callExec reads config.get('yes').
// Extend test/lib/commands/exec.js "npx --no-install @npmcli/npx-test"
// with inherited refusal, resolved IDs, and the CLI override.
#[test]
fn configured_no_declines_missing_exec_packages_before_the_child_runs() {
    let tmp = fixture("demo");
    let root = tmp.path();
    fs::write(root.join(".npmrc"), "yes=false\n").unwrap();
    let args = [
        "exec",
        "--package=demo@next",
        "--call",
        "echo invoked > marker",
    ];
    for out in [
        run(root, &args, false),
        run(root, &["exec", "-w", "workspace-a", "demo@1"], false),
    ] {
        let err = String::from_utf8_lossy(&out.stderr);
        let message = r#"npx canceled due to missing packages and no YES option: ["demo@1.0.0"]"#;
        assert!(err.contains(message), "{err}");
    }
    assert!(!root.join("marker").exists());
    assert!(!root.join("workspace-a/npm-exec-test-success").exists());
    assert!(!root.join("cache/_npx").exists());
    run(root, &["exec", "--yes", "demo@1"], true);
    assert!(root.join("npm-exec-test-success").is_file());
    assert!(!root.join("node_modules").exists());
}

#[test]
fn repeated_exec_requests_share_one_edge_and_keep_the_original_cache_key() {
    // npm/cli 7acc3775 workspaces/libnpmexec/lib/index.js hashes the full
    // request list and stores that list in _npx after reifying the cache.
    let tmp = fixture("create-demo");
    let root = tmp.path();
    let args = [
        "exec",
        "--yes",
        "--ignore-scripts",
        "--package=create-demo@next",
        "--package=create-demo@next",
        "--call",
        "echo invoked > marker",
    ];
    let install = root.join("cache/_npx/4bc3f01dde140e38");
    for _ in 0..2 {
        run(root, &args, true);
        assert!(root.join("marker").is_file());
        fs::remove_file(root.join("marker")).unwrap();
        let data = fs::read(install.join("package.json")).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&data).unwrap();
        let requests = json!(["create-demo@next", "create-demo@next"]);
        assert_eq!(saved["_npx"]["packages"], requests);
        assert_eq!(saved["dependencies"], json!({"create-demo":"^1.0.0"}));
        assert!(install.join("node_modules/create-demo/index.js").is_file());
    }
    assert!(!root.join("cache/_npx/0f988b02c716464a").exists());
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package-lock.json").exists());
}

#[test]
fn exec_forwards_public_lock_options_while_keeping_the_hidden_lock() {
    // npm/cli 7acc3775 workspaces/libnpmexec/lib/index.js overrides dryRun
    // and packageLockOnly. Other lock options pass through to Arborist.
    for (flag, version) in [
        ("--no-package-lock", 0),
        ("--lockfile-version=1", 1),
        ("--lockfile-version=2", 2),
        ("--no-format-package-lock", 3),
        ("--omit-lockfile-registry-resolved", 3),
    ] {
        let tmp = fixture("create-demo");
        let root = tmp.path();
        let args = [
            "exec",
            "--yes",
            "--ignore-scripts",
            flag,
            "--package=create-demo@next",
            "--call",
            "echo invoked > marker",
        ];
        run(root, &args, true);
        assert!(root.join("marker").is_file());
        assert!(!root.join("package-lock.json").exists());
        let install = root.join("cache/_npx/0f988b02c716464a");
        let path = install.join("package-lock.json");
        let hidden_path = install.join("node_modules/.package-lock.json");
        let raw = fs::read_to_string(hidden_path).unwrap();
        assert!(raw.contains("\n  \"packages\""));
        let hidden: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(hidden["lockfileVersion"], 3);
        assert!(hidden["packages"]["node_modules/create-demo"].is_object());
        if version == 0 {
            assert!(!path.exists());
            assert!(hidden.get("name").is_none());
            continue;
        }
        let raw = fs::read_to_string(path).unwrap();
        let compact = flag == "--no-format-package-lock";
        assert_eq!(raw.lines().count() == 1, compact);
        let public: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(public["name"], "0f988b02c716464a");
        assert_eq!(public["lockfileVersion"], version);
        assert_eq!(public.get("dependencies").is_some(), version < 3);
        assert_eq!(public.get("packages").is_some(), version > 1);
        assert_eq!(hidden["name"], public["name"]);
        if version == 3 {
            let omit = flag == "--omit-lockfile-registry-resolved";
            for lock in [public, hidden] {
                let node = &lock["packages"]["node_modules/create-demo"];
                assert_eq!(node.get("resolved").is_none(), omit);
                assert!(node["integrity"].is_string());
            }
        }
    }
}

#[test]
fn exec_saves_dependency_types_only_in_the_cache() {
    // npm/cli 7acc3775 libnpmexec reifies resolved IDs with save:true and
    // the requested save type. The caller's dependency maps stay untouched.
    for (flag, section, marker) in [
        ("--save-dev", "devDependencies", "dev"),
        ("--save-optional", "optionalDependencies", "optional"),
        ("--save-peer", "peerDependencies", "peer"),
        ("--save-bundle", "dependencies", "inBundle"),
    ] {
        let tmp = fixture("create-demo");
        let root = tmp.path();
        let original = fs::read(root.join("package.json")).unwrap();
        let args = [
            "exec",
            "--yes",
            "--ignore-scripts",
            flag,
            "--package=create-demo@next",
            "--call",
            "echo invoked > marker",
        ];
        run(root, &args, true);
        assert!(root.join("marker").is_file());
        assert_eq!(fs::read(root.join("package.json")).unwrap(), original);
        assert!(!root.join("package-lock.json").exists());
        let install = root.join("cache/_npx/0f988b02c716464a");
        let read = |file: &str| {
            let data = fs::read(install.join(file)).unwrap();
            serde_json::from_slice::<serde_json::Value>(&data).unwrap()
        };
        let pkg = read("package.json");
        assert_eq!(pkg[section]["create-demo"], "^1.0.0");
        if section != "dependencies" {
            assert!(pkg.get("dependencies").is_none());
        } else {
            assert_eq!(pkg["bundleDependencies"], json!(["create-demo"]));
        }
        let public = read("package-lock.json");
        let owner = &public["packages"][""];
        assert_eq!(owner[section], pkg[section]);
        if marker == "optional" {
            assert_eq!(owner["dependencies"]["create-demo"], "1.0.0");
        }
        for lock in [public, read("node_modules/.package-lock.json")] {
            let node = &lock["packages"]["node_modules/create-demo"];
            assert_eq!(node[marker], true, "{flag}: {node}");
        }
    }
}

#[cfg(unix)]
#[test]
fn exec_creates_locks_with_the_umask_and_preserves_a_private_mode() {
    use std::os::unix::fs::PermissionsExt;

    // npm/cli 7acc3775 shrinkwrap.js save uses fs.writeFile. Compare
    // against a regular file in the same directory under the same umask.
    let tmp = fixture("create-demo");
    let root = tmp.path();
    let args = [
        "exec",
        "--yes",
        "--ignore-scripts",
        "--package=create-demo@next",
        "--call",
        "echo invoked > marker",
    ];
    run(root, &args, true);
    let install = root.join("cache/_npx/0f988b02c716464a");
    let lock = install.join("package-lock.json");
    let reference = install.join("reference");
    fs::write(&reference, "").unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&lock), mode(&reference));
    fs::set_permissions(&lock, fs::Permissions::from_mode(0o600)).unwrap();
    let mut compact = args.to_vec();
    compact.insert(1, "--no-format-package-lock");
    let original = fs::read(&lock).unwrap();
    run(root, &compact, true);
    assert_eq!(fs::read(&lock).unwrap(), original);

    // Force a fresh reify under the original cache key.
    let modules = install.join("node_modules");
    fs::rename(modules, root.join("previous")).unwrap();
    run(root, &compact, true);
    assert_eq!(mode(&lock), 0o600);
    let contents = fs::read_to_string(lock).unwrap();
    assert_eq!(contents.lines().count(), 1);
}

#[test]
fn directory_exec_checks_engines_and_keeps_cache_locks_separate() {
    // npm/cli 7acc3775 workspaces/libnpmexec/lib/index.js resolves a
    // directory under the cache root and reifies it with flatOptions.
    for (flag, version) in [
        ("--engine-strict", -1),
        ("--no-package-lock", 0),
        ("--lockfile-version=1", 1),
        ("--lockfile-version=2", 2),
        ("--no-format-package-lock", 3),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let lib = root.join("lib");
        fs::create_dir(&lib).unwrap();
        fs::write(root.join("package.json"), "{}").unwrap();
        let pkg = r#"{"name":"lib","version":"1.0.0","engines":{"npm":"<1"}}"#;
        fs::write(lib.join("package.json"), pkg).unwrap();
        let args = [
            "exec",
            "--yes",
            "--ignore-scripts",
            flag,
            "--package=./lib",
            "--call",
            "echo invoked > marker",
        ];
        let out = run(root, &args, version >= 0);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(root.join("marker").is_file(), version >= 0);
        assert_eq!(fs::read_to_string(lib.join("package.json")).unwrap(), pkg);
        assert!(!lib.join("node_modules").exists());
        assert!(!root.join("package-lock.json").exists());
        if version < 0 {
            assert!(err.contains("EBADENGINE"), "{err}");
            continue;
        }
        assert_eq!(err.matches("EBADENGINE").count(), 2, "{err}");
        let mut entries = fs::read_dir(root.join("cache/_npx")).unwrap();
        let install = entries.next().unwrap().unwrap().path();
        let hidden = install.join("node_modules/.package-lock.json");
        let bytes = fs::read(hidden).unwrap();
        let lock: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(lock["lockfileVersion"], 3);
        assert_eq!(lock["packages"]["node_modules/lib"]["link"], true);
        assert_eq!(lock.get("name").is_some(), version != 0);
        let public = install.join("package-lock.json");
        if version == 0 {
            assert!(!public.exists());
            continue;
        }
        let raw = fs::read_to_string(public).unwrap();
        assert_eq!(raw.lines().count() == 1, version == 3);
        let lock: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(lock["lockfileVersion"], version);
        assert_eq!(lock.get("packages").is_some(), version > 1);
        if version < 3 {
            assert_eq!(lock["dependencies"]["lib"]["version"], "file:../../../lib");
        }
    }
}

#[test]
fn directory_exec_saves_the_requested_section_and_target_flags() {
    // npm/cli 7acc3775 libnpmexec directory requests add file: specs.
    // Shrinkwrap attaches the dependency flags to the target, not the link.
    for (flag, section, marker) in [
        ("--save-dev", "devDependencies", "dev"),
        ("--save-peer", "peerDependencies", "peer"),
        ("--save-optional", "optionalDependencies", "optional"),
        ("--save-bundle", "dependencies", "bundle"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("lib")).unwrap();
        let source = root.join("lib/package.json");
        let pkg = r#"{"name":"lib","version":"1.0.0"}"#;
        fs::write(&source, pkg).unwrap();
        fs::write(root.join("package.json"), "{}").unwrap();
        let args = [
            "exec",
            "--yes",
            "--ignore-scripts",
            flag,
            "--package=./lib",
            "--call",
            "echo invoked > marker",
        ];
        run(root, &args, true);
        let mut entries = fs::read_dir(root.join("cache/_npx")).unwrap();
        let install = entries.next().unwrap().unwrap().path();
        let read = |file: &str| {
            let data = fs::read(install.join(file)).unwrap();
            serde_json::from_slice::<serde_json::Value>(&data).unwrap()
        };
        let saved = read("package.json");
        let lock = read("package-lock.json");
        let owner = &lock["packages"][""];
        assert_eq!(saved[section]["lib"], "file:../../../lib");
        assert_eq!(owner[section], saved[section]);
        if marker == "optional" {
            assert!(saved.get("dependencies").is_none());
            assert_eq!(owner["dependencies"], saved[section]);
        }
        if marker == "bundle" {
            assert_eq!(saved["bundleDependencies"], json!(["lib"]));
            assert_eq!(owner["bundleDependencies"], json!(["lib"]));
        } else {
            for file in ["package-lock.json", "node_modules/.package-lock.json"] {
                let data = read(file);
                let table = &data["packages"];
                assert_eq!(table["../../../lib"][marker], true, "{data}");
                assert!(table["node_modules/lib"].get(marker).is_none());
            }
        }
        assert_eq!(fs::read_to_string(source).unwrap(), pkg);
        assert!(!root.join("node_modules").exists());
    }
}

#[test]
fn directory_exec_without_bin_links_never_exposes_the_source_command() {
    // npm/cli 7acc3775 libnpmexec reifies a directory even when Arborist's
    // binLinks option prevents publication of any launchers.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let lib = root.join("lib");
    fs::create_dir(&lib).unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::write(
        lib.join("package.json"),
        r#"{"name":"lib","version":"1.0.0","bin":{"cli-no-links":"index.js"}}"#,
    )
    .unwrap();
    let source = lib.join("index.js");
    let script = "#!/usr/bin/env node\nrequire('fs').writeFileSync('unexpected', 'yes')";
    fs::write(&source, script).unwrap();
    let args = [
        "exec",
        "--yes",
        "--ignore-scripts",
        "--no-bin-links",
        "--package=./lib",
        "--call",
        "echo invoked > marker",
    ];
    run(root, &args, true);
    assert!(root.join("marker").is_file());
    let mut entries = fs::read_dir(root.join("cache/_npx")).unwrap();
    let install = entries.next().unwrap().unwrap().path();
    let modules = install.join("node_modules");
    assert!(modules.join("lib/package.json").is_file());
    assert!(!modules.join(".bin").exists());
    let args = ["exec", "--yes", "--no-bin-links", "--", "./lib"];
    let out = run(root, &args, false);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("Missing installed executable"), "{err}");
    assert!(!modules.join(".bin").exists());
    assert!(!root.join("unexpected").exists());
    assert_eq!(fs::read_to_string(source).unwrap(), script);
}

#[test]
fn directory_exec_omits_inactive_links_without_discarding_the_source_metadata() {
    // npm/cli 7acc3775 build-ideal-tree.js #checkEngineAndPlatform marks
    // incompatible optional packages inert, even with --force.
    for mixed in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), "{}").unwrap();
        fs::create_dir(root.join("bad")).unwrap();
        fs::create_dir(root.join("good")).unwrap();
        let bad = r#"{"name":"bad","version":"1.0.0","engines":{"npm":"<1"}}"#;
        fs::write(root.join("bad/package.json"), bad).unwrap();
        let good = r#"{"name":"good","version":"1.0.0"}"#;
        fs::write(root.join("good/package.json"), good).unwrap();
        let mut args = vec!["exec", "--yes", "--ignore-scripts", "--engine-strict"];
        if mixed {
            args.extend(["--save-optional", "--force", "--package=./good"]);
        } else {
            args.extend(["--save-dev", "--omit=dev"]);
        }
        args.extend(["--package=./bad", "--call", "echo invoked > marker"]);
        if !mixed {
            // Node.shouldOmit keeps the external target in the engine check.
            let out = run(root, &args, false);
            assert!(String::from_utf8_lossy(&out.stderr).contains("EBADENGINE"));
            assert!(!root.join("marker").exists());
            args.retain(|arg| *arg != "--engine-strict");
        }
        let out = run(root, &args, true);
        let err = String::from_utf8_lossy(&out.stderr);
        let warnings = err.matches("EBADENGINE").count();
        assert_eq!(warnings, usize::from(!mixed), "{err}");
        assert!(root.join("marker").is_file());
        let mut entries = fs::read_dir(root.join("cache/_npx")).unwrap();
        let install = entries.next().unwrap().unwrap().path();
        let modules = install.join("node_modules");
        let bytes = fs::read(install.join("package-lock.json")).unwrap();
        let lock: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(lock["packages"]["node_modules/bad"]["link"], true);
        assert!(!modules.join("bad").exists());
        if mixed {
            assert!(modules.join("good/package.json").is_file());
            let bytes = fs::read(modules.join(".package-lock.json")).unwrap();
            let hidden: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let table = &hidden["packages"];
            assert!(table.get("node_modules/bad").is_none());
            assert_eq!(table["../../../bad"]["optional"], true);
            assert_eq!(table["node_modules/good"]["link"], true);
        } else {
            assert!(!modules.exists());
            assert_eq!(lock["packages"]["../../../bad"]["dev"], true);
        }
    }
}

// npm/cli 7acc3775 workspaces/libnpmexec/lib/run-script.js reads the
// normalized project package for npx and falls back to {} on failure.
#[test]
fn exec_call_exports_normalized_bins_or_an_empty_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("bin")).unwrap();
    fs::write(root.join("bin/hello"), "not an executable").unwrap();
    let probe = r#"const e = process.env
const row = [e.npm_package_name, e.npm_package_bin, e.npm_package_bin_app, e.npm_package_bin_hello]
console.log(JSON.stringify(row))"#;
    fs::write(root.join("probe.cjs"), probe).unwrap();
    for (pkg, expected) in [
        (
            json!({"name":"app","bin":"./bin/tool.js"}),
            json!(["app", null, "bin/tool.js", null]),
        ),
        (
            json!({"name":"app","directories":{"bin":"bin"}}),
            json!(["app", null, null, "bin/hello"]),
        ),
        (
            json!({"name":"app","bin":[1]}),
            json!([null, null, null, null]),
        ),
        // npm/cli 7acc3775 base-cmd.js checkDevEngines and
        // libnpmexec/lib/run-script.js both catch normalization failures.
        (
            json!({"name":"app","bin":[1],"devEngines":{"cpu":{"name":"impossible"}}}),
            json!([null, null, null, null]),
        ),
    ] {
        let body = pkg.to_string();
        fs::write(root.join("package.json"), &body).unwrap();
        let args = ["exec", "--silent", "--call", "node probe.cjs"];
        let out = run(root, &args, true);
        let row: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(row, expected, "{body}");
        assert_eq!(fs::read_to_string(root.join("package.json")).unwrap(), body);
    }
}

// npm/cli 7acc3775 lib/commands/exec.js execWorkspaces invokes libnpmexec's
// run-script.js separately, always with path set to the project root.
#[test]
fn workspace_exec_refreshes_project_metadata_between_calls() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"first","version":"1.0.0","bin":"./orig","workspaces":["a","b"]});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    for name in ["a", "b"] {
        let member = root.join(name);
        fs::create_dir(&member).unwrap();
        let pkg = json!({"name":name});
        fs::write(member.join("package.json"), pkg.to_string()).unwrap();
    }
    let probe = r#"const fs = require('fs'), e = process.env
const row = [e.npm_package_name, e.npm_package_bin_first, e.npm_package_bin_second]
fs.writeFileSync('row.json', JSON.stringify(row))
const pkg = JSON.parse(fs.readFileSync('../package.json'))
pkg.name = 'second'
pkg.bin = './updated'
fs.writeFileSync('../package.json', JSON.stringify(pkg))"#;
    fs::write(root.join("probe.cjs"), probe).unwrap();
    let args = [
        "exec",
        "--workspaces",
        "--loglevel=notice",
        "--call",
        "node ../probe.cjs",
    ];
    let out = run(root, &args, true);
    let row = |dir: &str| -> serde_json::Value {
        serde_json::from_slice(&fs::read(root.join(dir).join("row.json")).unwrap()).unwrap()
    };
    assert_eq!(row("a"), json!(["first", "orig", null]));
    assert_eq!(row("b"), json!(["second", null, "updated"]));
    let log = String::from_utf8(out.stderr).unwrap();
    assert!(log.contains("first@1.0.0 npx"), "{log}");
    assert!(log.contains("second@1.0.0 npx"), "{log}");
    assert_eq!(log.matches("node ../probe.cjs").count(), 1, "{log}");
}

// npm/cli 7acc3775 test/lib/commands/exec.js "finds workspace bin first"
// and workspaces/libnpmexec/lib/index.js pkgPaths.push(path). The project
// bin is the fallback, while the working directory remains the workspace.
#[test]
fn workspace_exec_falls_back_to_a_declared_project_bin() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    fs::create_dir(&app).unwrap();
    let owner = json!({
        "name":"root","version":"1.0.0","workspaces":["app"],
        "bin":{"root-only":"tool.js"}
    });
    fs::write(root.join("package.json"), owner.to_string()).unwrap();
    let mut pkg = json!({"name":"app","version":"1.0.0"});
    fs::write(app.join("package.json"), pkg.to_string()).unwrap();
    let script = r#"#!/usr/bin/env node
const row = [process.env.npm_package_name, ...process.argv.slice(2)]
require('fs').writeFileSync('seen', JSON.stringify(row))
"#;
    fs::write(root.join("tool.js"), script).unwrap();
    let args = ["exec", "--offline", "-w", "app", "--", "root-only", "arg"];
    run(root, &args, true);
    let capture = app.join("seen");
    let data: serde_json::Value = serde_json::from_slice(&fs::read(&capture).unwrap()).unwrap();
    assert_eq!(data, json!(["root", "arg"]));
    assert!(!root.join("seen").exists());
    fs::remove_file(&capture).unwrap();

    // set-path.js searches the selected workspace first when binLinks
    // suppresses the owner launcher. Both directories have an installed shim.
    for (dir, label) in [(root, "owner"), (app.as_path(), "workspace")] {
        let bin = dir.join("node_modules/.bin");
        fs::create_dir_all(&bin).unwrap();
        #[cfg(windows)]
        fs::write(bin.join("root-only.cmd"), format!("@echo {label}>seen\r\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let shim = bin.join("root-only");
            fs::write(&shim, format!("#!/bin/sh\necho {label} > seen\n")).unwrap();
            fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    run(
        root,
        &["exec", "--no-bin-links", "-w", "app", "--", "root-only"],
        true,
    );
    assert_eq!(fs::read_to_string(&capture).unwrap().trim(), "workspace");
    fs::remove_file(&capture).unwrap();

    // A declared but broken workspace executable must not redirect to the owner.
    pkg["bin"] = json!({"root-only":"absent.js"});
    fs::write(app.join("package.json"), pkg.to_string()).unwrap();
    run(root, &args, false);
    assert!(!capture.exists());
}

// npm/cli 7acc3775 workspaces/libnpmexec/lib/index.js replaces directory
// requests with fetchSpec before resolving bins and choosing the cache key.
#[test]
fn named_directory_requests_use_the_source_manifest_and_share_the_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let lib = root.join("lib");
    fs::create_dir(&lib).unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();
    let pkg = r#"{"name":"real","version":"1.0.0","bin":{"tool":"tool.js"}}"#;
    fs::write(lib.join("package.json"), pkg).unwrap();
    let script = "#!/usr/bin/env node\nrequire('fs').writeFileSync('seen',process.argv[2])";
    fs::write(lib.join("tool.js"), script).unwrap();
    let spec = "alias@file:./lib";
    let args = [
        "exec",
        "--yes",
        "--allow-directory=none",
        "--",
        spec,
        "blocked",
    ];
    let err = run(root, &args, false);
    assert!(String::from_utf8_lossy(&err.stderr).contains("EALLOWDIRECTORY"));
    assert!(!root.join("seen").exists());
    assert!(!root.join("cache/_npx").exists());

    for tail in [
        &["--", spec, "implicit"][..],
        &["--package", spec, "--", "tool", "explicit"],
        &["--", "./lib", "plain"],
    ] {
        let mut args = vec!["exec", "--yes", "--ignore-scripts"];
        args.extend_from_slice(tail);
        run(root, &args, true);
        let marker = root.join("seen");
        assert_eq!(fs::read_to_string(&marker).unwrap(), *tail.last().unwrap());
        fs::remove_file(marker).unwrap();
    }
    let mut entries = fs::read_dir(root.join("cache/_npx")).unwrap();
    let entry = entries.next().unwrap().unwrap().path();
    assert!(entries.next().is_none());
    let bytes = fs::read(entry.join("package.json")).unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(saved["dependencies"], json!({"real":"file:../../../lib"}));
    assert_eq!(fs::read_to_string(lib.join("package.json")).unwrap(), pkg);
    assert!(!root.join("node_modules").exists());
}

// npm/cli 7acc3775 workspaces/libnpmexec/lib/index.js missingFromTree:
// only an implicit directory command sets yes=true. Explicit --package
// requests must check the npx tree before accepting a negative answer.
#[test]
fn exec_no_refuses_only_missing_explicit_directory_links() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let lib = root.join("lib");
    fs::create_dir(&lib).unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();
    let pkg = r#"{"name":"real","version":"1.0.0","bin":{"tool":"tool.js"}}"#;
    fs::write(lib.join("package.json"), pkg).unwrap();
    let script = "#!/usr/bin/env node\nrequire('fs').writeFileSync('implicit','ok')";
    fs::write(lib.join("tool.js"), script).unwrap();
    let args = [
        "exec",
        "--no",
        "--ignore-scripts",
        "--package=alias@file:./lib",
        "--call",
        "echo invoked > marker",
    ];
    let out = run(root, &args, false);
    let err = String::from_utf8_lossy(&out.stderr);
    let summary = "npx canceled due to missing packages and no YES option:";
    assert!(err.contains(summary) && err.contains("file:"), "{err}");
    assert!(!root.join("marker").exists());
    let cache = root.join("cache/_npx");
    let entry = fs::read_dir(cache).unwrap().next().unwrap().unwrap().path();
    assert!(!entry.join("package.json").exists());
    assert!(!entry.join("node_modules").exists());

    run(root, &["exec", "--no", "--", "./lib"], true);
    assert!(root.join("implicit").is_file());
    assert!(entry.join("node_modules/real").is_symlink());
    run(root, &args, true);
    assert!(root.join("marker").is_file());
    assert_eq!(fs::read_to_string(lib.join("package.json")).unwrap(), pkg);
}

// npm/cli 7acc3775 test/lib/commands/exec.js "runs in workspace path".
// libnpmexec resolves directory packages with npa(pkg) before changing
// the child's runPath. A second lib under the workspace must not win.
#[test]
fn exec_resolves_directory_requests_at_invocation_before_workspace_dispatch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    let pkg = r#"{"name":"owner","version":"1.0.0","workspaces":["app"]}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    fs::create_dir(&app).unwrap();
    let pkg = r#"{"name":"app","version":"1.0.0"}"#;
    fs::write(app.join("package.json"), pkg).unwrap();
    for (dir, label) in [(root, "owner"), (app.as_path(), "workspace")] {
        let lib = dir.join("lib");
        fs::create_dir(&lib).unwrap();
        let pkg = json!({"name":"tool","version":"1.0.0","bin":{"tool":"tool.js"}});
        fs::write(lib.join("package.json"), pkg.to_string()).unwrap();
        let script = format!(
            "#!/usr/bin/env node\nrequire('fs').writeFileSync('seen','{label}:' + process.argv[2])"
        );
        fs::write(lib.join("tool.js"), script).unwrap();
    }
    for tail in [
        &["--", "./lib", "./lib"][..],
        &["--package=./lib", "--", "tool", "./lib"],
    ] {
        let mut args = vec!["exec", "-w", "app", "--yes", "--ignore-scripts"];
        args.extend_from_slice(tail);
        run(root, &args, true);
        let marker = app.join("seen");
        assert_eq!(fs::read_to_string(&marker).unwrap(), "owner:./lib");
        fs::remove_file(marker).unwrap();
        assert!(!root.join("seen").exists());
    }
    let args = [
        "exec",
        "--prefix",
        "app",
        "--yes",
        "--ignore-scripts",
        "--",
        "./lib",
        "prefix",
    ];
    run(root, &args, true);
    assert_eq!(fs::read_to_string(root.join("seen")).unwrap(), "owner:prefix");
    assert!(!app.join("seen").exists());
}

// npm/cli 7acc3775 test/lib/commands/exec.js "finds workspace bin first",
// extended to the hasPkgBin branch with Arborist binLinks disabled.
#[test]
fn no_bin_links_skips_project_sources_but_keeps_installed_shims() {
    let tmp = fixture("demo");
    let root = tmp.path();
    let pkg = json!({
        "name":"host", "version":"1.0.0", "bin":{"npx-test":"index.js"},
        "dependencies":{"demo":"1.0.0"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        root.join("index.js"),
        "#!/usr/bin/env node\nrequire('fs').writeFileSync('project-ran','yes')",
    )
    .unwrap();
    let args = ["exec", "--no-bin-links", "--", "npx-test"];
    let out = run(root, &args, false);
    assert!(String::from_utf8_lossy(&out.stderr).contains("Missing installed executable"));
    assert!(!root.join("project-ran").exists());

    run(
        root,
        &["install", "--offline", "--ignore-scripts", "--no-audit"],
        true,
    );
    fs::copy(root.join("index.js"), root.join("source/index.js")).unwrap();
    let explicit = [
        "exec",
        "--no-bin-links",
        "--package=./source",
        "--",
        "npx-test",
    ];
    for command in [
        &args[..],
        &["exec", "--no-bin-links", "--", "./source"],
        &explicit,
    ] {
        run(root, command, true);
        fs::remove_file(root.join("npm-exec-test-success")).unwrap();
        assert!(!root.join("project-ran").exists());
    }
    run(root, &["exec", "--", "npx-test"], true);
    assert!(root.join("project-ran").is_file());
}

// npm/cli@7acc3775 exec.js callExec and @npmcli/config set-envs.js.
#[test]
fn exec_keeps_pack_destination_out_of_the_call_arguments() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let probe = "console.log(process.env.npm_config_pack_destination)";
    fs::write(root.join("probe.cjs"), probe).unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();
    for mut args in [
        vec!["--pack-destination", "dist", "exec"],
        vec!["exec", "--pack-destination=dist"],
    ] {
        args.extend(["--silent", "--call", "node probe.cjs"]);
        let out = run(root, &args, true);
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "dist");
        assert!(!root.join("dist").exists());
    }
}

// npm/cli 7acc3775 exec.js execWorkspaces resolves the workspace list
// before callExec, including the "call with args" case in test/lib/commands/exec.js.
#[test]
fn configured_workspace_errors_precede_exec_call_usage() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"host","workspaces":["workspace-a"]});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::create_dir(root.join("workspace-a")).unwrap();
    fs::write(root.join("workspace-a/package.json"), "{}").unwrap();
    fs::write(root.join(".npmrc"), "workspace=missing\n").unwrap();
    let call = "--call=echo ran > marker";
    let out = run(root, &["exec", call, "extra"], false);
    let log = String::from_utf8(out.stderr).unwrap();
    assert!(log.contains("No workspaces found"), "{log}");
    assert!(log.contains("--workspace=missing"), "{log}");
    assert!(!log.contains("EUSAGE"), "{log}");
    let out = run(root, &["exec", "-w", "workspace-a", call, "extra"], false);
    let log = String::from_utf8(out.stderr).unwrap();
    assert!(log.contains("EUSAGE"), "{log}");
    assert!(!log.contains("No workspaces found"), "{log}");
    assert!(!root.join("marker").exists());
    assert!(!root.join("workspace-a/marker").exists());
}

// npm/cli 7acc3775 base-cmd.js setWorkspaces reads include-workspace-root
// from the loaded config before get-workspaces.js tests the map size.
#[test]
fn exec_applies_configured_include_root_before_rejecting_an_empty_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
    fs::write(root.join(".npmrc"), "include-workspace-root=true\n").unwrap();
    let marker = root.join("marker");
    let call = "--call=echo ran > marker";
    for flag in ["--workspaces", "--workspace=missing"] {
        let args = ["exec", flag, "--no-include-workspace-root", call];
        let out = run(root, &args, false);
        let log = String::from_utf8(out.stderr).unwrap();
        assert!(log.contains("No workspaces found"), "{log}");
        assert!(!marker.exists());
        run(root, &["exec", flag, call], true);
        assert_eq!(fs::read_to_string(&marker).unwrap().trim(), "ran");
        fs::remove_file(&marker).unwrap();
    }
}

// npm/cli 7acc3775 workspaces/libnpmexec/test/local.js
// "npm exec sequential workspace runs with same-named local bins".
// Exercise both selector orders, plus a third workspace with only a root bin.
#[test]
fn sequential_workspace_exec_keeps_same_named_bins_local_to_each_member() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let bin = json!({"shared-bin":"cli.cjs"});
    let pkg = json!({"name":"host","workspaces":["a","b","c"],"bin":bin});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let script = |label: &str| format!("#!/usr/bin/env node\nconsole.log('{label}')");
    fs::write(root.join("cli.cjs"), script("root")).unwrap();
    for name in ["a", "b", "c"] {
        let dir = root.join(name);
        fs::create_dir(&dir).unwrap();
        let mut pkg = json!({"name":name,"version":"1.0.0"});
        if name != "c" {
            pkg["bin"] = bin.clone();
            fs::write(dir.join("cli.cjs"), script(name)).unwrap();
        }
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    let all = ["exec", "--workspaces", "--silent", "--", "shared-bin"];
    let out = run(root, &all, true);
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(text.lines().collect::<Vec<_>>(), ["a", "b", "root"]);
    let reverse = ["exec", "-w", "b", "-w", "a", "--silent", "--", "shared-bin"];
    let out = run(root, &reverse, true);
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(text.lines().collect::<Vec<_>>(), ["b", "a"]);
}

// npm/cli 7acc3775 workspaces/libnpmexec/test/local.js "local file system path".
// Pacote's DirFetcher.manifest normalizes the source before npx cache setup.
#[test]
fn directory_exec_rejects_empty_content_before_creating_a_cache_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::create_dir(root.join("source")).unwrap();
    let file = root.join("source/package.json");
    for content in ["null", "false", "0", r#""""#] {
        fs::write(&file, content).unwrap();
        for args in [
            &["exec", "--", "./source"][..],
            &["exec", "--package=./source", "--", "probe"],
        ] {
            let out = run(root, args, false);
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains("Can not normalize without content"), "{err}");
            assert!(!err.contains("EJSONPARSE"), "{err}");
            assert!(!root.join("cache/_npx").exists());
            assert_eq!(fs::read_to_string(&file).unwrap(), content);
        }
    }
}
