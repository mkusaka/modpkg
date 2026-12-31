//! npm/cli workspaces/libnpmexec/test/prompt.js. Use synthetic resolution
//! and extraction, real Arborist layout and no network or executable scripts.
use modpkg_arborist::{Edge, Error, Node};
use modpkg_libnpmexec::{
    cache::{Prompt, RegistryCache},
    strict_allow_scripts_preflight::Policy,
};
use serde_json::{Value, json};
use std::{fs, path::Path};

const PACKAGE: &str = "@npmcli/create-index";
fn manifest(edge: &Edge) -> Result<Value, Error> {
    let name = &edge.name;
    let base = name.rsplit('/').next().unwrap();
    Ok(json!({
        "name":name,"version":"1.0.0",
        "resolved":format!("https://example.invalid/{name}/-/{base}-1.0.0.tgz"),
        "integrity":"sha512-58S9QDqG0Xx27YwPSt9fJxivjYl432YCwfDMfZ+71RAqUrZef7LrKQZ3LHLOwCS4FLNBplP533Zx895SeOCHvA=="
    }))
}
fn extract(node: &Node, dir: &Path) -> Result<(), Error> {
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join("package.json"),
        json!({"name":node.name,"version":node.version}).to_string(),
    )
    .unwrap();
    Ok(())
}
fn run(tty: bool, ci: bool, yes: Option<bool>, response: &str, expect_install: bool) {
    let temp = tempfile::tempdir().unwrap();
    let cache = RegistryCache {
        path: Some(temp.path()),
        prompt: Prompt { yes, ci, tty },
        policy: Policy::default(),
        reify: Default::default(),
    };
    let mut prompted = false;
    let mut warned = false;
    let result=cache.prepare(&[PACKAGE.into()],manifest,extract,|msg,default|{
        assert_eq!(msg,"Need to install the following packages:\n@npmcli/create-index@1.0.0\nOk to proceed? ");
        assert_eq!(default,"y");
        prompted=true;
        Ok(response.into())
    },|title,message|{
        assert_eq!(title,"exec");
        assert_eq!(message,"The following package was not found and will be installed: @npmcli/create-index@1.0.0");
        warned=true;
    });
    assert_eq!(prompted, yes.is_none() && tty && !ci);
    assert_eq!(warned, yes.is_none() && (!tty || ci));
    let install = temp.path().join("e7ce50d8d2d8ec11");
    let pkg = install
        .join("node_modules")
        .join(PACKAGE)
        .join("package.json");
    if expect_install {
        assert_eq!(result.unwrap(), install);
        assert!(pkg.is_file());
        let root: Value =
            serde_json::from_slice(&fs::read(install.join("package.json")).unwrap()).unwrap();
        assert_eq!(root["_npx"]["packages"], json!([PACKAGE]));
    } else {
        assert!(result.unwrap_err().contains("canceled"));
        assert!(!pkg.exists());
    }
}
#[test]
fn accepts() {
    run(true, false, None, "y", true)
}
#[test]
fn refuses() {
    run(true, false, None, "n", false)
}
#[test]
fn no_install() {
    run(true, false, Some(false), "", false)
}
#[test]
fn no_tty() {
    run(false, false, None, "", true)
}
#[test]
fn ci_mode() {
    run(true, true, None, "", true)
}
#[test]
fn multiple_packages() {
    let temp = tempfile::tempdir().unwrap();
    let mut warned = false;
    let cache = RegistryCache {
        path: Some(temp.path()),
        prompt: Prompt {
            ci: true,
            tty: true,
            yes: None,
        },
        policy: Policy::default(),
        reify: Default::default(),
    };
    let packages = [PACKAGE.to_owned(), "@npmcli/create-test".to_string()];
    let install = cache
        .prepare(
            &packages,
            manifest,
            extract,
            |_, _| panic!(),
            |title, msg| {
                assert_eq!(title, "exec");
                assert!(
                    msg.starts_with("The following packages were not found and will be installed:")
                );
                for name in &packages {
                    assert!(msg.contains(&format!("{name}@1.0.0")))
                }
                warned = true;
            },
        )
        .unwrap();
    assert!(warned);
    for name in &packages {
        assert!(
            install
                .join("node_modules")
                .join(name)
                .join("package.json")
                .is_file()
        )
    }
}
#[test]
fn missing_cache() {
    let cache = RegistryCache {
        path: None,
        prompt: Prompt::default(),
        policy: Policy::default(),
        reify: Default::default(),
    };
    assert_eq!(
        cache
            .prepare(
                &["file:./a".into()],
                manifest,
                extract,
                |_, _| panic!(),
                |_, _| panic!()
            )
            .unwrap_err(),
        "Must provide a valid npxCache path"
    );
}

#[test]
fn reject_after_extract() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = RegistryCache {
        path: Some(tmp.path()),
        prompt: Prompt {
            yes: Some(true),
            ..Default::default()
        },
        policy: Policy {
            strict_allow_scripts: true,
            ..Default::default()
        },
        reify: Default::default(),
    };
    let err = cache
        .with_install(
            &["native-exec".into()],
            manifest,
            |node, dir| {
                extract(node, dir)?;
                fs::write(dir.join("binding.gyp"), "{}").unwrap();
                Ok(())
            },
            |_, _| panic!(),
            |_, _| panic!(),
            |_, _| -> Result<(), String> { panic!("unexpected command") },
        )
        .unwrap_err();
    assert!(err.contains("ESTRICTALLOWSCRIPTS"), "{err}");
    assert!(
        err.contains("native-exec@1.0.0 (install: node-gyp rebuild)"),
        "{err}"
    );
}

// Exercise generated local bins through the real shims after reification.
// No downloaded code or external metadata participates in these tests.
fn registry_run(root: &Path, packages: &[&str], version: &str, call: Option<&str>) {
    use modpkg_libnpmexec::{exec_installed, needs_install};
    use modpkg_run_script::RunOptions;
    let dir = root.join("npxCache");
    let cache = RegistryCache {
        path: Some(&dir),
        prompt: Prompt {
            yes: Some(true),
            ..Default::default()
        },
        policy: Policy::default(),
        reify: Default::default(),
    };
    let specs = packages.iter().map(|p| p.to_string()).collect::<Vec<_>>();
    let implicit = call.is_none();
    let args = if implicit { specs.clone() } else { vec![] };
    assert!(needs_install(
        root,
        if implicit { &[] } else { &specs },
        &args
    ));
    let status=cache.with_install(&specs,|edge|{
        let mut pkg=manifest(edge)?;
        pkg["version"]=version.into();
        pkg["resolved"]=pkg["resolved"].as_str().unwrap().replace("1.0.0",version).into();
        let bin=edge.name.rsplit('/').next().unwrap();
        pkg["bin"]=json!({(bin):"bin-file.js"});
        Ok(pkg)
    },|node,dest|{
        fs::create_dir_all(dest).unwrap();
        fs::write(dest.join("package.json"),json!({"name":node.name,"version":node.version,"bin":node.package["bin"]}).to_string()).unwrap();
        fs::write(dest.join("bin-file.js"),r#"#!/usr/bin/env node
const pkg = require('./package.json')
const name = pkg.name.replace('/', '-')
require('fs').writeFileSync(name, JSON.stringify({value:'packages-'+pkg.version,args:process.argv.slice(2)}))
"#).unwrap();
        Ok(())
    },|_,_|panic!(),|_,_|panic!(),|prefix,names|exec_installed(root,RunOptions::new(root,"npx"),prefix,names,implicit,call,&args)).unwrap();
    assert_eq!(status, 0);
    for raw in packages {
        let name = modpkg_npm_package_arg::npa(raw, root)
            .unwrap()
            .name
            .unwrap();
        let output = root.join(name.replace('/', "-"));
        let actual: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        assert_eq!(
            actual,
            json!({"value":format!("packages-{version}"),"args":[]})
        );
        fs::remove_file(output).unwrap();
    }
}

#[test]
fn no_local_packages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    registry_run(root, &[PACKAGE], "2.0.0", None);
    let file = root.join("npxCache/e7ce50d8d2d8ec11/package.json");
    assert!(file.is_file());
    assert!(!root.join("package.json").exists());
    assert!(!root.join("node_modules").exists());
}

#[test]
fn version_range_tag_mismatch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let local = root.join("node_modules").join(PACKAGE);
    fs::create_dir_all(&local).unwrap();
    let original =
        json!({"name":PACKAGE,"version":"2.0.0","bin":{"create-index":"bin-file.js"}}).to_string();
    fs::write(local.join("package.json"), &original).unwrap();
    for (spec, version) in [("1.0.0", "1.0.0"), ("^1.0.0", "1.0.0"), ("latest", "2.0.0")] {
        registry_run(root, &[&format!("{PACKAGE}@{spec}")], version, None);
        assert_eq!(
            fs::read_to_string(local.join("package.json")).unwrap(),
            original
        );
    }
}

#[test]
fn multiple_commands() {
    let tmp = tempfile::tempdir().unwrap();
    for command in ["create-index", "create-test"] {
        assert!(!tmp.path().join(format!("@npmcli-{command}")).exists());
    }
    registry_run(
        tmp.path(),
        &["@npmcli/create-test", PACKAGE],
        "2.0.0",
        Some("create-test && create-index"),
    );
}

#[test]
fn refresh_cached_range() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let local = root.join("node_modules").join(PACKAGE);
    fs::create_dir_all(&local).unwrap();
    fs::write(
        local.join("package.json"),
        json!({"name":PACKAGE,"version":"1.0.0"}).to_string(),
    )
    .unwrap();
    for version in ["2.0.0", "2.0.1"] {
        registry_run(root, &["@npmcli/create-index@^2.0.0"], version, None);
    }
}

fn global_fixture(root: &Path, name: &str, version: &str) {
    let package = root.join("node_modules").join(name);
    let bin = name.rsplit('/').next().unwrap();
    fs::create_dir_all(&package).unwrap();
    fs::write(
        package.join("package.json"),
        json!({"name":name,"version":version,"bin":{(bin):"bin-file.js"}}).to_string(),
    )
    .unwrap();
    fs::write(package.join("bin-file.js"),r#"#!/usr/bin/env node
const pkg = require('./package.json')
const args = process.argv.slice(2)
if (pkg.name === 'a') args.shift()
require('fs').writeFileSync('result',JSON.stringify({value:'local-'+pkg.version,args,created:__filename}))
"#).unwrap();
}

#[test]
fn global_packages() {
    use modpkg_libnpmexec::exec_global;
    use modpkg_run_script::RunOptions;
    let root = tempfile::tempdir().unwrap();
    let prefix = root.path().join("global");
    for (name, args) in [
        ("a", json!([])),
        ("@npmcli/create-test", json!(["resfile"])),
    ] {
        global_fixture(&prefix, name, "1.0.0");
        let code = exec_global(
            &prefix,
            RunOptions::new(root.path(), "npx"),
            name,
            &["resfile".into()],
        )
        .unwrap();
        assert_eq!(code, Some(0));
        let data: Value =
            serde_json::from_slice(&fs::read(root.path().join("result")).unwrap()).unwrap();
        assert_eq!(data["args"], args);
        assert_eq!(data["value"], "local-1.0.0");
        let file = Path::new(data["created"].as_str().unwrap());
        assert_eq!(
            file.canonicalize().unwrap(),
            prefix
                .join("node_modules")
                .join(name)
                .join("bin-file.js")
                .canonicalize()
                .unwrap()
        );
    }
}

#[test]
fn shallow_global_versions() {
    use modpkg_libnpmexec::exec_global;
    use modpkg_run_script::RunOptions;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let request =
        |spec: &str| exec_global(&prefix, RunOptions::new(root, "npx"), spec, &[]).unwrap();
    assert_eq!(request(PACKAGE), None);
    registry_run(root, &[PACKAGE], "2.0.0", None);
    global_fixture(&prefix, "@npmcli/A", "1.0.0");
    global_fixture(&prefix, "@npmcli/B", "1.0.0");
    global_fixture(&prefix.join("node_modules/@npmcli/B"), "@npmcli/A", "2.0.0");
    assert_eq!(request("@npmcli/A@2.0.0"), None);
    registry_run(root, &["@npmcli/A@2.0.0"], "2.0.0", None);
    assert_eq!(request("@npmcli/A@1.0.0"), Some(0));
    let data: Value = serde_json::from_slice(&fs::read(root.join("result")).unwrap()).unwrap();
    assert_eq!(data["args"], json!([]));
    assert_eq!(data["value"], "local-1.0.0");
    assert!(
        Path::new(data["created"].as_str().unwrap())
            .ends_with("global/node_modules/@npmcli/A/bin-file.js")
    );
}

#[test]
fn identical_approved_pins_keep_their_request_list_but_install_each_name_once() {
    let temp = tempfile::tempdir().unwrap();
    let cache = RegistryCache {
        path: Some(temp.path()),
        prompt: Prompt {
            yes: Some(true),
            ..Default::default()
        },
        policy: Policy::default(),
        reify: Default::default(),
    };
    let packages = [
        "desk-fixture@1.0.0",
        "ink-fixture@1.0.0",
        "desk-fixture@1.0.0",
    ]
    .map(str::to_string);
    let dir = cache
        .prepare(
            &packages,
            manifest,
            extract,
            |_, _| unreachable!(),
            |_, _| unreachable!(),
        )
        .unwrap();
    // npm 12.2.3 includes the repeated request in the cache directory key.
    assert_eq!(dir, temp.path().join("b75ff32989c6d064"));
    let saved: Value =
        serde_json::from_slice(&fs::read(dir.join("package.json")).unwrap()).unwrap();
    assert_eq!(
        saved,
        json!({"dependencies":{"desk-fixture":"^1.0.0","ink-fixture":"^1.0.0"},"_npx":{"packages":packages}})
    );
    for name in ["desk-fixture", "ink-fixture"] {
        assert!(
            dir.join("node_modules")
                .join(name)
                .join("package.json")
                .is_file()
        );
    }
}

#[test]
fn ambiguous_or_unapproved_repeat_requests_never_enter_resolution() {
    for (first, second, yes) in [
        ("desk-fixture@1.0.0", "desk-fixture@2.0.0", Some(true)),
        ("desk-fixture@^1", "desk-fixture@^1", Some(true)),
        ("desk-fixture@1.0.0", "desk-fixture@1.0.0", Some(false)),
        ("desk-fixture@1.0.0", "desk-fixture@1.0.0", None),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let cache = RegistryCache {
            path: Some(temp.path()),
            prompt: Prompt {
                yes,
                ..Default::default()
            },
            policy: Policy::default(),
            reify: Default::default(),
        };
        let out = cache.prepare(
            &[first.into(), second.into()],
            |_| unreachable!(),
            |_, _| unreachable!(),
            |_, _| unreachable!(),
            |_, _| unreachable!(),
        );
        assert_eq!(out.unwrap_err(), "Invalid registry package request");
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
    }
}

#[test]
fn registry_request_keys_use_pinned_npm_english_order_for_punctuation() {
    use modpkg_libnpmexec::cache::cache_key;
    for (specs, expected) in [
        (
            &["desk-note@1.0.0", "desk_note@1.0.0"][..],
            "362aad03cb66ed59",
        ),
        (
            &["desk.note@1.0.0", "desk-note@1.0.0", "desk_note@1.0.0"],
            "a03e5a334d8044c3",
        ),
        (&["tool@1.0.0", "@pkg/kit@1.0.0"], "90d7c0a2924f579b"),
    ] {
        let mut input: Vec<_> = specs.iter().map(|s| s.to_string()).collect();
        assert_eq!(cache_key(&input), expected);
        input.reverse();
        assert_eq!(cache_key(&input), expected);
    }
}

#[test]
fn saved_registry_dependencies_follow_npm_english_order_without_sorting_the_request() {
    let temp = tempfile::tempdir().unwrap();
    let cache = RegistryCache {
        path: Some(temp.path()),
        prompt: Prompt {
            yes: Some(true),
            ..Default::default()
        },
        policy: Policy::default(),
        reify: Default::default(),
    };
    let specs = ["desk.note@1.0.0", "desk-note@1.0.0", "desk_note@1.0.0"].map(str::to_string);
    let dir = cache
        .prepare(
            &specs,
            manifest,
            extract,
            |_, _| unreachable!(),
            |_, _| unreachable!(),
        )
        .unwrap();
    assert_eq!(dir, temp.path().join("a03e5a334d8044c3"));
    let saved: Value =
        serde_json::from_slice(&fs::read(dir.join("package.json")).unwrap()).unwrap();
    assert_eq!(saved["_npx"]["packages"], json!(specs));
    let deps = saved["dependencies"].as_object().unwrap();
    assert_eq!(
        deps.keys().map(String::as_str).collect::<Vec<_>>(),
        ["desk_note", "desk-note", "desk.note"]
    );
    assert!(deps.values().all(|range| range == "^1.0.0"));
}

#[test]
fn saved_dependency_keys_enumerate_integer_names_before_english_string_keys() {
    let temp = tempfile::tempdir().unwrap();
    let cache = RegistryCache {
        path: Some(temp.path()),
        prompt: Prompt {
            yes: Some(true),
            ..Default::default()
        },
        policy: Policy::default(),
        reify: Default::default(),
    };
    let specs = ["2@1.0.0", "10@1.0.0", "01@1.0.0", "desk_note@1.0.0"].map(str::to_string);
    let dir = cache
        .prepare(
            &specs,
            manifest,
            extract,
            |_, _| unreachable!(),
            |_, _| unreachable!(),
        )
        .unwrap();
    assert_eq!(dir, temp.path().join("3bfc4d3b9aaae35f"));
    let saved: Value =
        serde_json::from_slice(&fs::read(dir.join("package.json")).unwrap()).unwrap();
    assert_eq!(saved["_npx"]["packages"], json!(specs));
    let keys: Vec<_> = saved["dependencies"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, ["2", "10", "01", "desk_note"]);
}
