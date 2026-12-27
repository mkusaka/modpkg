//! npm/cli workspaces/arborist/test/unreviewed-scripts.js
use modpkg_arborist::unreviewed_scripts::{collect, collect_with, strict_error, Options, Pending};
use serde_json::{json, Value};

fn node(name: &str, scripts: Value) -> Value {
    json!({
        "name":name, "packageName":name, "version":"1.0.0",
        "resolved":format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz"),
        "location":format!("node_modules/{name}"),"isRegistryDependency":true,
        "package":{"name":name,"version":"1.0.0","scripts":scripts}
    })
}

fn scripted(name: &str) -> Value {
    node(name, json!({"install":"x"}))
}

#[test]
fn ignored() {
    let nodes = [scripted("pkg")];
    let mut opts = Options {
        ignore_scripts: true,
        ..Default::default()
    };
    assert!(collect(Some(&nodes), &Value::Null, opts).is_empty());
    opts = Options {
        ignore_scripts: true,
        include_when_ignored: true,
        ..Default::default()
    };
    assert_eq!(collect(Some(&nodes), &Value::Null, opts).len(), 1);
}

#[test]
fn allow_all() {
    let opts = Options {
        allow_all_scripts: true,
        ..Default::default()
    };
    assert!(collect(Some(&[scripted("pkg")]), &Value::Null, opts).is_empty());
}

#[test]
fn missing_inventory() {
    for inventory in [None, Some(&[][..])] {
        assert!(collect(inventory, &Value::Null, Options::default()).is_empty());
    }
}

#[test]
fn excluded_nodes() {
    for flag in ["isProjectRoot", "isWorkspace", "isLink", "inBundle"] {
        let mut item = scripted("a");
        item[flag] = true.into();
        assert!(collect(Some(&[item]), &Value::Null, Options::default()).is_empty());
    }
}

#[test]
fn inert() {
    let mut item = scripted("fsevents");
    item["inert"] = true.into();
    assert!(collect(Some(&[item]), &Value::Null, Options::default()).is_empty());
}

#[test]
fn disconnected() {
    let mut nodes = ["orphan", "attached", "linked", "required", "unknown"].map(|name| {
        let mut item = scripted(name);
        item["isRegistryDependency"] = false.into();
        item["extraneous"] = (name != "required").into();
        if name != "unknown" {
            item["linksIn"] = json!([]);
        }
        item
    });
    nodes[1]["parent"] = json!({});
    nodes[2]["linksIn"] = json!([{}]);
    let skip = |skip_extraneous| Options {
        skip_extraneous,
        ..Default::default()
    };
    for policy in [Value::Null, json!({"orphan":false})] {
        for filter in [false, true] {
            let pending = collect(Some(&nodes), &policy, skip(filter));
            let retained: Vec<_> = pending.iter().map(|p| p.node).collect();
            assert!(retained.into_iter().eq(&nodes[usize::from(filter)..]));
        }
    }
    nodes[2]["linksIn"] = json!([]);
    assert!(collect(Some(&nodes[2..3]), &Value::Null, skip(true)).is_empty());
}

#[test]
fn irrelevant() {
    let items = [node("pkg", json!({"test":"jest","prepare":"build"}))];
    assert!(collect(Some(&items), &Value::Null, Options::default()).is_empty());
}

#[test]
fn ordered_events() {
    let items = [
        node("a", json!({"preinstall":"pre"})),
        node("b", json!({"install":"inst"})),
        node("c", json!({"postinstall":"post"})),
    ];
    let list = collect(Some(&items), &Value::Null, Options::default());
    assert_eq!(list.len(), 3);
    for (entry, item) in list.iter().zip(&items) {
        assert!(std::ptr::eq(entry.node, item));
        assert_eq!(json!(entry.scripts), item["package"]["scripts"]);
    }
}

#[test]
fn reviewed() {
    let items = ["allowed", "denied", "pending"].map(scripted);
    let rules = json!({"allowed":true,"denied":false});
    let list = collect(Some(&items), &rules, Options::default());
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].node["name"], "pending");
}

#[test]
fn reviewed_links() {
    let mut item = scripted("local");
    item["resolved"] = Value::Null;
    item["isRegistryDependency"] = false.into();
    let root = std::env::current_dir().unwrap();
    item["root"] = json!({"path":root});
    item["path"] = json!(root.join("local"));
    item["realpath"] = item["path"].clone();
    item["linksIn"] = json!([{"resolved":"file:../local"}]);
    let inventory = [item];
    for policy in [json!({"file:../local":false}), json!({"file:local":true})] {
        assert!(collect(Some(&inventory), &policy, Options::default()).is_empty());
    }
}

#[test]
fn synthetic_node_gyp() {
    let items = [node("native", json!({})), node("pure-js", json!({}))];
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("binding.gyp"), "{}").unwrap();
    std::fs::write(
        dir.path().join("package.json"),
        items[0]["package"].to_string(),
    )
    .unwrap();
    let list = collect_with(Some(&items), &Value::Null, Options::default(), |item| {
        let path = (item["name"] == "native").then(|| dir.path());
        modpkg_arborist::install_scripts::get_install_scripts(
            &item["package"],
            item["resolved"].as_str(),
            Some(true),
            false,
            path,
        )
    });
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].node["name"], "native");
    assert_eq!(list[0].scripts["install"], "node-gyp rebuild");
}

#[test]
fn strict_failure() {
    let mut second = node("b", json!({"preinstall":"pre","postinstall":"post"}));
    second["package"]["version"] = json!("2.0.0");
    let items = [node("a", json!({"install":"do-a"})), second];
    let list = collect(Some(&items), &Value::Null, Options::default());
    let error = strict_error(&list, Some("FIX IT."));
    assert_eq!(error.code, "ESTRICTALLOWSCRIPTS");
    assert_eq!(
        error.message,
        concat!(
            "--strict-allow-scripts: 2 package(s) have install scripts not covered by allowScripts:\n",
            "  a@1.0.0 (install: do-a)\n",
            "  b@2.0.0 (preinstall: pre; postinstall: post)\nFIX IT."
        )
    );
}

fn no_package(remediation: Option<&str>) -> String {
    let item = json!({"name":"c"});
    let pending = Pending {
        node: &item,
        scripts: [("install".into(), json!("x"))].into_iter().collect(),
    };
    let error = strict_error(&[pending], remediation);
    assert_eq!(error.code, "ESTRICTALLOWSCRIPTS");
    error.message
}

#[test]
fn fallback_name() {
    assert!(no_package(Some("go.")).ends_with("\n  c (install: x)\ngo."));
}

#[test]
fn default_options() {
    assert!(no_package(None).contains("\n  c (install: x)\n"));
}
