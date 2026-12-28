//! Port of selected test/lib/commands/{ls,explain}.js cases.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn manifest(base: &Path, key: &str, pkg: Value) {
    let path = base.join(key);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
}

fn run(base: &Path, args: &[&str], success: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .args(args)
        .current_dir(base)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}
fn read_json(base: &Path, args: &[&str], success: bool) -> Value {
    let mut args = args.to_vec();
    args.push("--json");
    serde_json::from_str(&run(base, &args, success)).unwrap()
}

#[test]
fn explain_some_nodes() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    for (location, pkg) in [
        ("", json!({"dependencies":{"baz":"1"}})),
        (
            "node_modules/foo",
            json!({"name":"foo","version":"1.2.3","dependencies":{"bar":"*"}}),
        ),
        ("node_modules/bar", json!({"name":"bar","version":"1.2.3"})),
        (
            "node_modules/baz",
            json!({"name":"baz","version":"1.2.3","dependencies":{"foo":"*","bar":"2"}}),
        ),
        (
            "node_modules/baz/node_modules/bar",
            json!({"name":"bar","version":"2.3.4"}),
        ),
        (
            "node_modules/baz/node_modules/extra",
            json!({"name":"extra","version":"99.9999.999999","description":"extraneous package"}),
        ),
    ] {
        manifest(base, location, pkg);
    }
    let path = base.join("node_modules/foo");
    for arg in ["node_modules/foo", path.to_str().unwrap()] {
        let output = read_json(base, &["explain", arg], true);
        assert_eq!(output[0]["name"], "foo");
        assert_eq!(output[0]["version"], "1.2.3");
        assert_eq!(output[0]["dependents"][0]["from"]["name"], "baz");
    }
    let all = read_json(base, &["explain", "bar"], true);
    assert_eq!(all.as_array().unwrap().len(), 2);
    assert_eq!(all[0]["version"], "1.2.3");
    assert_eq!(all[1]["version"], "2.3.4");
    let selected = read_json(base, &["explain", "bar@1"], true);
    assert_eq!(selected, json!([all[0]]));
    let extra = read_json(base, &["explain", "extra"], true);
    assert_eq!(extra[0]["extraneous"], true);
    assert!(run(base, &["explain", "foo"], true).contains("foo@\"*\" from baz@1.2.3"));
    run(base, &["explain"], false);
    run(base, &["explain", "absent"], false);
}

#[test]
fn depth_dedupe_and_missing() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    manifest(
        base,
        "",
        json!({"name":"foo","version":"1.0.0","dependencies":{"a":"1","b":"2"},"optionalDependencies":{"opt":"*"}}),
    );
    manifest(
        base,
        "node_modules/a",
        json!({"name":"a","version":"1.0.0","dependencies":{"b":"2"}}),
    );
    manifest(
        base,
        "node_modules/b",
        json!({"name":"b","version":"2.0.0","dependencies":{"a":"1"}}),
    );
    let mut output = json!({"version":"1.0.0","name":"foo","dependencies":{"a":{"version":"1.0.0","overridden":false},"b":{"version":"2.0.0","overridden":false},"opt":{}}});
    assert_eq!(read_json(base, &["ls"], true), output);
    output["dependencies"]["a"]["dependencies"] = json!({"b":{"version":"2.0.0"}});
    output["dependencies"]["b"]["dependencies"] = json!({"a":{"version":"1.0.0"}});
    assert_eq!(read_json(base, &["ls", "--all"], true), output);
    assert_eq!(read_json(base, &["ls", "--depth=1"], true), output);
    let text = run(base, &["ls", "--all"], true);
    assert!(text.contains("b@2.0.0 deduped"));
    assert!(text.contains("UNMET OPTIONAL DEPENDENCY opt@*"));
    manifest(
        base,
        "",
        json!({"name":"foo","version":"1.0.0","dependencies":{"a":"2","z":"1"}}),
    );
    let result = read_json(base, &["ls"], false);
    assert_eq!(
        result["dependencies"]["a"]["invalid"],
        "\"2\" from the root project"
    );
    assert_eq!(result["dependencies"]["z"]["missing"], true);
    assert_eq!(result["error"]["code"], "ELSPROBLEMS");
}

#[test]
fn lockfile_only() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let root = json!({"name":"foo","version":"1.0.0","dependencies":{"a":"1"}});
    manifest(base, "", root.clone());
    fs::write(
        base.join("package-lock.json"),
        json!({"lockfileVersion":3,"packages":{"":root,"node_modules/a":{"version":"1.0.0"}}})
            .to_string(),
    )
    .unwrap();
    let result = read_json(base, &["ls", "--package-lock-only"], true);
    assert_eq!(result["dependencies"]["a"]["version"], "1.0.0");
}

#[test]
fn normalized_location_separators() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    manifest(base, "", json!({"name":"root","dependencies":{"foo":"1"}}));
    manifest(
        base,
        "node_modules/foo",
        json!({"name":"foo","version":"1.0.0"}),
    );
    let out = read_json(base, &["explain", r".\node_modules\foo\"], true);
    assert_eq!(out[0]["location"], "node_modules/foo");
}

#[cfg(unix)]
#[test]
fn absolute_location_under_symlinked_root() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("real");
    let alias = dir.path().join("alias");
    manifest(&base, "", json!({"name":"root","dependencies":{"foo":"1"}}));
    manifest(
        &base,
        "node_modules/foo",
        json!({"name":"foo","version":"1.0.0"}),
    );
    std::os::unix::fs::symlink(&base, &alias).unwrap();
    let path = alias.join("node_modules/foo");
    let out = read_json(&base, &["explain", path.to_str().unwrap()], true);
    assert_eq!(out[0]["location"], "node_modules/foo");
}

#[test]
fn ll_and_parseable_paths() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    manifest(
        base,
        "",
        json!({"name":"app","version":"1.0.0","dependencies":{"dep":"1"}}),
    );
    manifest(
        base,
        "node_modules/dep",
        json!({"name":"dep","version":"1.2.0","license":"MIT"}),
    );
    let long = read_json(base, &["ll"], true);
    assert_eq!(long, read_json(base, &["ls", "-l"], true));
    assert_eq!(long["_dependencies"]["dep"], "1");
    assert_eq!(long["dependencies"]["dep"]["license"], "MIT");
    let root = Path::new(long["path"].as_str().unwrap());
    let dep = root.join("node_modules").join("dep");
    assert_eq!(long["dependencies"]["dep"]["path"], json!(dep));
    let paths = run(base, &["la", "--parseable"], true);
    assert_eq!(
        paths.lines().collect::<Vec<_>>(),
        [
            format!("{}:app@1.0.0", root.display()),
            format!("{}:dep@1.2.0", dep.display()),
        ]
    );
}

#[test]
fn omit_only_filters_direct_edges() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    manifest(
        root,
        "",
        json!({"name":"root","dependencies":{"a":"*"},"devDependencies":{"d":"*"},"optionalDependencies":{"opt":"*"},"peerDependencies":{"p":"*"}}),
    );
    manifest(
        root,
        "node_modules/a",
        json!({"name":"a","version":"1.0.0","optionalDependencies":{"opt":"*"}}),
    );
    for name in ["d", "opt", "p"] {
        manifest(
            root,
            &format!("node_modules/{name}"),
            json!({"name":name,"version":"1.0.0"}),
        );
    }
    let out = read_json(
        root,
        &[
            "ls",
            "--all",
            "--omit=dev",
            "--omit",
            "optional",
            "--omit=peer",
        ],
        true,
    );
    assert_eq!(out["dependencies"].as_object().unwrap().len(), 1);
    assert_eq!(
        out["dependencies"]["a"]["dependencies"]["opt"]["version"],
        "1.0.0"
    );
    let out = read_json(root, &["ls", "--omit=dev", "--include=dev"], true);
    assert_eq!(out["dependencies"]["d"]["version"], "1.0.0");
}

#[test]
fn workspace_selection_and_hoisted_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    manifest(
        root,
        "",
        json!({"name":"root","workspaces":["packages/*"],"dependencies":{"shared":"1"}}),
    );
    for (name, dep) in [("a", "first"), ("b", "second")] {
        manifest(
            root,
            &format!("packages/{name}"),
            json!({"name":name,"version":"1.0.0","dependencies":{(dep):"1","shared":"1"}}),
        );
    }
    for name in ["first", "second", "shared"] {
        manifest(
            root,
            &format!("node_modules/{name}"),
            json!({"name":name,"version":"1.0.0"}),
        );
    }
    fs::write(root.join(".npmrc"), "install-strategy=linked\n").unwrap();
    let out = read_json(root, &["ls", "-w", "a"], true);
    assert_eq!(out["dependencies"].as_object().unwrap().len(), 1, "{out}");
    assert_eq!(
        out["dependencies"]["a"]["dependencies"]["first"]["version"],
        "1.0.0"
    );
    let out = read_json(root, &["ls", "-w", "b", "--include-workspace-root"], true);
    assert_eq!(out["dependencies"].as_object().unwrap().len(), 2, "{out}");
    assert_eq!(out["dependencies"]["shared"]["version"], "1.0.0");
    let out = read_json(root, &["ls", "--no-workspaces"], true);
    assert_eq!(out["dependencies"].as_object().unwrap().len(), 1);
    assert_eq!(out["dependencies"]["shared"]["version"], "1.0.0");
    let out = read_json(root, &["explain", "first", "-w", "a"], true);
    assert_eq!(out[0]["dependents"][0]["from"]["name"], "a");
    run(root, &["explain", "first", "-w", "b"], false);
    run(root, &["explain", "first", "--no-workspaces"], false);
    run(root, &["explain", "shared", "--no-workspaces"], true);
}

#[test]
fn workspace_link_resolution_and_declared_missing_links() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = json!({"name":"root","version":"1.0.0","workspaces":["packages/*"],"dependencies":{"@org/a":"*"}});
    manifest(root, "", pkg.clone());
    let a = json!({"name":"@org/a","version":"1.2.3"});
    let b = json!({"name":"b","version":"1.0.0"});
    manifest(root, "packages/a", a.clone());
    manifest(root, "packages/b", b.clone());
    fs::write(
        root.join("package-lock.json"),
        json!({"lockfileVersion":3,"packages":{
            "":pkg,"packages/a":a,"packages/b":b,
            "node_modules/@org/a":{"link":true,"resolved":"packages/a"},
            "node_modules/b":{"link":true,"resolved":"packages/b"}
        }})
        .to_string(),
    )
    .unwrap();
    let frozen = read_json(root, &["ls", "--package-lock-only"], true);
    assert_eq!(
        frozen["dependencies"]["@org/a"]["resolved"],
        "file:../../packages/a"
    );
    assert_eq!(
        frozen["dependencies"]["b"]["resolved"],
        "file:../packages/b"
    );
    let implicit = read_json(
        &root.join("packages/a"),
        &["ls", "--package-lock-only"],
        true,
    );
    assert_eq!(implicit["dependencies"].as_object().unwrap().len(), 1);
    assert_eq!(
        implicit["dependencies"]["@org/a"],
        frozen["dependencies"]["@org/a"]
    );
    let actual = read_json(root, &["ls"], false);
    assert_eq!(actual["dependencies"]["@org/a"]["missing"], true);
    assert!(
        actual["dependencies"]["@org/a"]["required"]
            .as_str()
            .unwrap()
            .starts_with("file:")
    );
    assert_eq!(actual["dependencies"]["b"]["missing"], true);
    assert!(actual["dependencies"]["b"].get("required").is_none());
    let scoped = read_json(root, &["ls", "-w", "b"], true);
    assert!(scoped.get("dependencies").is_none());
    let linked = read_json(root, &["ls", "--install-strategy=linked"], false);
    assert_eq!(linked["dependencies"]["@org/a"]["missing"], true);
    assert_eq!(
        linked["dependencies"]["b"]["resolved"],
        "file:../packages/b"
    );
}

#[test]
fn selected_workspace_link_dependencies_reset_depth() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = json!({"name":"root","workspaces":["packages/*"]});
    let a = json!({"name":"a","version":"1.0.0","dependencies":{"b":"1"}});
    let b = json!({"name":"b","version":"1.0.0","dependencies":{"third":"*"}});
    manifest(root, "", pkg.clone());
    manifest(root, "packages/a", a.clone());
    manifest(root, "packages/b", b.clone());
    fs::write(
        root.join("package-lock.json"),
        json!({"lockfileVersion":3,"packages":{
            "":pkg,"packages/a":a,"packages/b":b,
            "node_modules/a":{"link":true,"resolved":"packages/a"},
            "node_modules/b":{"link":true,"resolved":"packages/b"},
            "node_modules/third":{"version":"2.0.0"}
        }})
        .to_string(),
    )
    .unwrap();
    let value = read_json(
        root,
        &["ls", "--package-lock-only", "--depth=0", "-w", "a"],
        true,
    );
    assert_eq!(
        value["dependencies"]["a"]["dependencies"]["b"]["dependencies"]["third"]["version"],
        "2.0.0"
    );
}

#[test]
fn explicit_and_transitive_bundle_explanations() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    manifest(
        root,
        "",
        json!({"name":"project","dependencies":{"a":"1","plain":"1"},"bundledDependencies":["a"]}),
    );
    manifest(
        root,
        "node_modules/a",
        json!({"name":"a","version":"1.0.0","dependencies":{"hoisted":"1","nested":"1"}}),
    );
    for (loc, name) in [
        ("node_modules/hoisted", "hoisted"),
        ("node_modules/a/node_modules/nested", "nested"),
        ("node_modules/plain", "plain"),
    ] {
        manifest(root, loc, json!({"name":name,"version":"1.0.0"}));
    }
    let direct = read_json(root, &["explain", "a"], true);
    assert_eq!(direct[0]["bundled"], true);
    assert_eq!(direct[0]["dependents"][0]["bundled"], true);
    for name in ["hoisted", "nested", "plain"] {
        let result = read_json(root, &["explain", name], true);
        assert_eq!(result[0]["bundled"], name != "plain");
        assert!(result[0]["dependents"][0].get("bundled").is_none());
    }
}

// npm 12.2.3 sorts complete package IDs before assigning the first expansion.
#[test]
fn lock_only_shared_dependencies_follow_package_id_order() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = json!({"name":"root","dependencies":{"remark":"1","remark-gfm":"1","remarks":"1"}});
    manifest(root, "", pkg.clone());
    let parent = json!({"version":"1.0.0","dependencies":{"shared":"1"}});
    let lock = json!({"lockfileVersion":3,"packages":{
        "":pkg,"node_modules/remark":parent,"node_modules/remark-gfm":parent,"node_modules/remarks":parent,
        "node_modules/shared":{"version":"1.2.3","resolved":"https://example.invalid/shared.tgz","dependencies":{"leaf":"1"}},
        "node_modules/leaf":{"version":"1.1.0"}
    }});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    for option in ["--depth=1", "--all"] {
        let value = read_json(root, &["ls", "--package-lock-only", option], true);
        let parents = &value["dependencies"];
        assert_eq!(
            parents
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["remark-gfm", "remark", "remarks"]
        );
        let first = &parents["remark-gfm"]["dependencies"]["shared"];
        assert_eq!(first["overridden"], false);
        assert_eq!(first["resolved"], "https://example.invalid/shared.tgz");
        assert_eq!(first.get("dependencies").is_some(), option == "--all");
        for repeated in ["remark", "remarks"] {
            assert_eq!(
                parents[repeated]["dependencies"]["shared"],
                json!({"version":"1.2.3"})
            );
        }
    }
}

#[test]
fn explain_synthesizes_absent_workspace_links_only_with_linked_strategy() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    manifest(root, "", json!({"name":"root","workspaces":["apps/*"]}));
    manifest(root, "apps/api", json!({"name":"api","version":"1.0.0"}));
    let plain = read_json(root, &["explain", "api"], true);
    assert_eq!(plain[0]["extraneous"], true);
    assert!(plain[0]["isWorkspace"].is_null());
    assert!(plain[0].get("linksIn").is_none());
    let linked = read_json(root, &["explain", "api", "--install-strategy=linked"], true);
    assert_eq!(linked[0]["isWorkspace"], true);
    assert_eq!(linked[0]["linksIn"][0]["location"], "node_modules/api");
}

#[test]
fn dependency_selection_filters_ls_root_edges_but_keeps_explanations() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    manifest(
        root,
        "",
        json!({
            "name":"root",
            "version":"1.0.0",
            "dependencies":{"prod":"1"},
            "devDependencies":{"dev":"1"},
            "optionalDependencies":{"opt":"1"},
            "peerDependencies":{"peer":"1"}
        }),
    );
    for name in ["dev", "opt", "peer", "prod", "transitive"] {
        let mut pkg = json!({"name":name,"version":"1.0.0"});
        if name == "prod" {
            pkg["optionalDependencies"] = json!({"transitive":"1"});
        }
        manifest(root, &format!("node_modules/{name}"), pkg);
    }
    let query = |args: &[&str], flags: &[&str], env: &str| -> Value {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .args(args)
            .arg("--json")
            .args(flags)
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("NODE_ENV", env)
            .env("npm_config_offline", "true")
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {flags:?}: {out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let cases: &[(&[&str], &str)] = &[
        (&["--production"], "opt peer prod"),
        (&["--only", "production"], "opt peer prod"),
        (&["--production", "false"], "dev opt peer prod"),
        (&["--production", "--dev"], "dev opt peer prod"),
        (&["--production", "--include=dev"], "dev opt peer prod"),
        (&["--only=prod", "--also", "dev"], "dev opt peer prod"),
        (&["--omit", "dev", "--no-production"], "dev opt peer prod"),
        (&["--no-optional"], "dev peer prod"),
        (&["--optional=false", "--omit=peer"], "dev prod"),
        (&["--omit=peer", "--omit=optional"], "dev prod"),
    ];
    for &(flags, expected) in cases {
        let result = query(&["ls", "--all"], flags, "development");
        let deps = &result["dependencies"];
        let entries = deps.as_object().unwrap();
        let mut names: Vec<_> = entries.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names.join(" "), expected, "{flags:?}");
        assert_eq!(
            deps["prod"]["dependencies"]["transitive"]["version"],
            "1.0.0"
        );
        let reason = query(&["explain", "dev"], flags, "development");
        assert_eq!(reason[0]["name"], "dev");
        assert_eq!(reason[0]["dev"], true);
    }
    let before = query(
        &["--production", "true", "--optional", "false", "list"],
        &[],
        "development",
    );
    let after = query(&["ls"], &["--production", "--no-optional"], "development");
    assert_eq!(before, after);
    let dev = query(&["--production", "false", "ls"], &[], "production");
    assert_eq!(dev["dependencies"]["dev"]["version"], "1.0.0");
    let why = query(
        &["--only", "prod", "--dev", "true", "why", "dev"],
        &[],
        "development",
    );
    assert_eq!(why[0]["name"], "dev");
    let production = query(&["ls"], &[], "production");
    assert!(production["dependencies"].get("dev").is_none());
    fs::write(root.join(".npmrc"), "omit[]=dev\nomit[]=peer\n").unwrap();
    let configured = query(&["ls"], &["--include=dev"], "development");
    assert_eq!(configured["dependencies"]["dev"]["version"], "1.0.0");
    assert!(configured["dependencies"].get("peer").is_none());
}

#[test]
fn project_workspace_config_yields_to_explicit_read_command_switches() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    manifest(
        root,
        "",
        json!({"name":"team","workspaces":["packages/*"],"dependencies":{"direct":"1"}}),
    );
    manifest(
        root,
        "node_modules/direct",
        json!({"name":"direct","version":"1.0.0","funding":"https://example.org/direct"}),
    );
    manifest(
        root,
        "packages/member",
        json!({"name":"member","version":"1.0.0","dependencies":{"leaf":"1"}}),
    );
    manifest(
        root,
        "node_modules/leaf",
        json!({"name":"leaf","version":"1.0.0","funding":"https://example.org/leaf"}),
    );
    let link = root.join("node_modules/member");
    #[cfg(unix)]
    std::os::unix::fs::symlink("../packages/member", link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(root.join("packages/member"), link).unwrap();

    let reference = |args: &[&str], success: bool| {
        let npm = std::env::var_os("MODPKG_NPM_ORACLE")?;
        let output = Command::new("node")
            .arg(npm)
            .args(args)
            .args(["--offline", "--no-update-notifier", "--json"])
            .current_dir(root)
            .output()
            .unwrap();
        assert_eq!(output.status.success(), success, "{args:?}: {output:?}");
        success.then(|| serde_json::from_slice::<Value>(&output.stdout).unwrap())
    };
    let check = |options: &[&str], include: bool, direct: bool| {
        let mut args = vec!["ls"];
        args.extend_from_slice(options);
        let out = read_json(root, &args, true);
        assert_eq!(out["dependencies"]["member"].is_object(), include, "{out}");
        assert_eq!(out["dependencies"]["direct"].is_object(), direct, "{out}");
        if let Some(expected) = reference(&args, true) {
            assert_eq!(expected["dependencies"]["member"].is_object(), include);
            assert_eq!(expected["dependencies"]["direct"].is_object(), direct);
        }
        args[0] = "fund";
        let funding = read_json(root, &args, true);
        // fund.js applies named workspace filters but ignores --no-workspaces.
        assert_eq!(funding["length"], if include { 1 } else { 2 }, "{funding}");
        if let Some(expected) = reference(&args, true) {
            assert_eq!(expected["length"], funding["length"]);
        }
        args[0] = "explain";
        args.push("leaf");
        run(root, &args, include);
        let _ = reference(&args, include);
    };
    fs::write(root.join(".npmrc"), "workspaces=false\n").unwrap();
    check(&[], false, true);
    check(&["--workspaces"], true, false);
    fs::write(root.join(".npmrc"), "workspaces=true\n").unwrap();
    check(&[], true, false);
    check(&["--no-workspaces"], false, true);
    check(&["--include-workspace-root"], true, true);
    fs::write(
        root.join(".npmrc"),
        "workspace[]=member\ninclude-workspace-root=true\n",
    )
    .unwrap();
    check(&[], true, true);
    check(&["--no-include-workspace-root"], true, false);
    fs::remove_file(root.join(".npmrc")).unwrap();

    // explain.js skips an empty filter. Named members also include their
    // direct extraneous children through Arborist.workspaceDependencySet.
    manifest(root, "", json!({"name":"team","workspaces":["packages/*"]}));
    manifest(
        root,
        "packages/member/node_modules/loose",
        json!({"name":"loose","version":"1.0.0"}),
    );
    for args in [
        ["explain", "leaf", "--no-workspaces"],
        ["explain", "loose", "--workspace=member"],
    ] {
        let actual = read_json(root, &args, true);
        assert_eq!(actual[0]["name"], args[1]);
        if let Some(expected) = reference(&args, true) {
            assert_eq!(actual[0]["location"], expected[0]["location"]);
        }
    }
}
