//! npm/cli calc-dep-flags.js and rebuild.js, mirrored by tools/omit-lifecycle.py.
//! The workspace reaches three optional root packages via different edge types.
use modpkg_arborist::{Arborist, Flags, ReifyOptions};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path};

const NAMES: [&str; 6] = [
    "dev-mix", "dev-only", "dev-peer", "opt-only", "peer-mix", "prod-mix",
];
const PROBE: &str = r#"
    const keys = ['dev', 'optional', 'peer', 'dev_optional']
    const flags = keys.map(key => process.env['npm_package_' + key] || '')
    require('node:fs').writeFileSync('observed.json', JSON.stringify([process.env.NODE_ENV, ...flags]))
"#;
const PREPARE: &str = r#"
    const fs = require('node:fs')
    const modules = '../../node_modules'
    const done = fs.readdirSync(modules).filter(name =>
        fs.existsSync(modules + '/' + name + '/observed.json'))
    fs.appendFileSync('prepared', JSON.stringify(done.sort()) + '\n')
"#;

fn setup(root: &Path) -> Arborist {
    let member = root.join("packages/member");
    fs::create_dir_all(&member).unwrap();
    let project = json!({
        "name":"project","version":"1.0.0","workspaces":["packages/*"],
        "optionalDependencies":{
            "prod-mix":"file:prod-mix.tgz","dev-mix":"file:dev-mix.tgz",
            "peer-mix":"file:peer-mix.tgz","opt-only":"file:opt-only.tgz"
        },
        "devDependencies":{"dev-only":"file:dev-only.tgz","dev-peer":"file:dev-peer.tgz"}
    });
    let mut workspace = json!({
        "version":"1.0.0","dependencies":{"prod-mix":"file:../../prod-mix.tgz"},
        "devDependencies":{"dev-mix":"file:../../dev-mix.tgz"},
        "peerDependencies":{"peer-mix":"1.0.0","dev-peer":"1.0.0"},
        "peerDependenciesMeta":{"dev-peer":{"optional":true}}
    });
    let mut lock = json!({"lockfileVersion":3,"requires":true,"packages":{
        "":project,"packages/member":workspace,
        "node_modules/member":{"resolved":"packages/member","link":true}
    }});
    let mut policy = json!({});
    for name in NAMES {
        let spec = format!("file:{name}.tgz");
        policy[&spec] = true.into();
        // Extraction is injected below. Validate only real, project-local paths.
        fs::write(root.join(format!("{name}.tgz")), "").unwrap();
        lock["packages"][format!("node_modules/{name}")] = json!({
            "version":"1.0.0","resolved":spec,"hasInstallScript":true,
            "integrity":"sha1-2jmj7l5rSw0yVb/vlWAYkK/YBwk="
        });
    }
    lock["packages"]["node_modules/dev-only"]["dev"] = true.into();
    lock["packages"]["node_modules/opt-only"]["optional"] = true.into();
    lock["packages"]["node_modules/dev-mix"]["devOptional"] = true.into();
    lock["packages"]["node_modules/dev-peer"]["devOptional"] = true.into();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    workspace["name"] = "member".into();
    workspace["scripts"] = json!({"prepare":"node prepare.cjs"});
    fs::write(member.join("package.json"), workspace.to_string()).unwrap();
    fs::write(member.join("prepare.cjs"), PREPARE).unwrap();
    let env = BTreeMap::from([("NODE_ENV".into(), "fixture".into())]);
    Arborist::new(root)
        .with_script_policy(policy)
        .with_script_options(env, None, false)
}

#[test]
fn shared_omit_flags_at_install_and_workspace_prepare() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let arb = setup(root);
    let public = root.join("package-lock.json");
    let original = fs::read(&public).unwrap();
    // A workspace optional peer can supply the optional half of a shared
    // dependency. Omitting dev and peer together still keeps this package.
    let graph = arb.frozen_tree().unwrap();
    let flags = graph.calc_dep_flags(Flags::default());
    let overlap = Flags {
        dev_optional: true,
        ..Default::default()
    };
    assert_eq!(flags["node_modules/dev-peer"], overlap);
    assert_eq!(flags["node_modules/dev-mix"], overlap);
    assert_eq!(flags["node_modules/peer-mix"], Flags::default());
    assert_eq!(flags["node_modules/prod-mix"], Flags::default());
    for (dev, optional, peer) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
        (true, false, true),
        (true, true, false),
        (false, true, true),
        (true, true, true),
    ] {
        let options = ReifyOptions {
            omit: Flags {
                dev,
                optional,
                peer,
                ..Default::default()
            },
            ..Default::default()
        };
        arb.reify_with_options(options, |node, path| {
            let pkg = json!({"name":node.name,"version":"1.0.0",
                "scripts":{"install":"node probe.cjs"}});
            fs::create_dir_all(path).unwrap();
            fs::write(path.join("package.json"), pkg.to_string()).unwrap();
            fs::write(path.join("probe.cjs"), PROBE).unwrap();
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read(&public).unwrap(), original);
        let bytes = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
        let hidden: Value = serde_json::from_slice(&bytes).unwrap();
        let mut expected = Vec::new();
        for name in NAMES {
            let present = match name {
                "dev-only" => !dev,
                "opt-only" => !optional,
                "dev-mix" | "dev-peer" => !(dev && optional),
                _ => true,
            };
            let loc = format!("node_modules/{name}");
            let record = &hidden["packages"][&loc];
            assert_eq!(record.is_object(), present, "{name}");
            assert_eq!(root.join(&loc).is_dir(), present, "{name}");
            if !present {
                continue;
            }
            expected.push(name);
            let mut values = vec![if dev { "production" } else { "fixture" }];
            for (field, active) in [
                ("dev", name == "dev-only"),
                ("optional", name == "opt-only"),
                ("peer", false),
                ("devOptional", matches!(name, "dev-mix" | "dev-peer")),
            ] {
                let value = record.get(field).and_then(Value::as_bool);
                assert_eq!(value, active.then_some(true), "{name}");
                values.push(if active { "1" } else { "" });
            }
            let bytes = fs::read(root.join(loc).join("observed.json")).unwrap();
            let observed: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(observed, json!(values), "{name}");
        }
        // prepare must run exactly once, after all retained installation hooks.
        let prepared = root.join("packages/member/prepared");
        let bytes = fs::read(&prepared).unwrap();
        let order: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(order, json!(expected));
        fs::remove_file(prepared).unwrap();
    }
}
