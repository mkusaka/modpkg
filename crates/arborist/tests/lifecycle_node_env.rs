//! npm/cli workspaces/config/lib/definitions/definitions.js buildOmitList:
//! omitting dev sets NODE_ENV for every lifecycle child of this invocation.
use modpkg_arborist::{Arborist, Flags, ReifyOptions};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

fn write_package(dir: &Path, pkg: &Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        dir.join("capture.cjs"),
        r#"require('node:fs').writeFileSync(
          process.env.npm_lifecycle_event + '.env', process.env.NODE_ENV || 'unset'
        )"#,
    )
    .unwrap();
}

#[test]
fn omit_dev_overrides_child_environment_only_for_the_current_install() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let project = json!({
        "name":"project",
        "version":"1.0.0",
        "workspaces":["packages/*"],
        "dependencies":{"dep":"1.0.0"},
        "scripts":{
            "preinstall":"node capture.cjs",
            "dependencies":"node capture.cjs",
            "postinstall":"node capture.cjs"
        }
    });
    write_package(root, &project);
    write_package(
        &root.join("packages/member"),
        &json!({"name":"member","version":"1.0.0","scripts":{"prepare":"node capture.cjs"}}),
    );
    let lock = json!({"lockfileVersion":3,"packages":{
        "":{"name":"project","version":"1.0.0","workspaces":["packages/*"],
            "dependencies":{"dep":"1.0.0"}},
        "packages/member":{"version":"1.0.0"},
        "node_modules/member":{"link":true,"resolved":"packages/member"},
        "node_modules/dep":{
            "version":"1.0.0",
            "hasInstallScript":true,
            "resolved":"https://registry.npmjs.org/dep/-/dep-1.0.0.tgz",
            "integrity":"sha1-2jmj7l5rSw0yVb/vlWAYkK/YBwk="
        }
    }});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let env = BTreeMap::from([("NODE_ENV".into(), "fixture".into())]);
    let arb = Arborist::new(root)
        .with_script_policy(json!({"dep":true}))
        .with_script_options(env, None, false);
    let parent = std::env::var_os("NODE_ENV");
    for (dev, ignore_scripts, expected) in [
        (true, false, "production"),
        (false, false, "fixture"),
        (true, true, ""),
    ] {
        let options = ReifyOptions {
            omit: Flags {
                dev,
                ..Default::default()
            },
            strict_allow_scripts: true,
            run_root_scripts: true,
            ignore_scripts,
            ..Default::default()
        };
        arb.reify_with_options(options, |node, path| {
            assert_eq!(node.name, "dep");
            let pkg = json!({
                "name":"dep","version":"1.0.0","scripts":{"install":"node capture.cjs"}
            });
            write_package(path, &pkg);
            Ok(())
        })
        .unwrap();
        for entry in [
            "preinstall.env",
            "dependencies.env",
            "postinstall.env",
            "node_modules/dep/install.env",
            "packages/member/prepare.env",
        ] {
            let path = root.join(entry);
            if ignore_scripts {
                assert!(!path.exists(), "{entry}");
            } else {
                let value =
                    fs::read_to_string(&path).unwrap_or_else(|err| panic!("{entry}: {err}"));
                assert_eq!(value, expected, "{entry}");
                fs::remove_file(path).unwrap();
            }
        }
        assert_eq!(std::env::var_os("NODE_ENV"), parent);
    }
}
