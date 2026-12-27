//! npm/cli test/lib/commands/pkg.js and its TAP output snapshots.
use serde_json::{Value, json};
use std::{fs, process::Command};

fn pkg(before: Value, args: &[&str], expected: Option<&str>) -> Value {
    let root = tempfile::tempdir().unwrap();
    let manifest = root.path().join("package.json");
    fs::write(&manifest, before.to_string()).unwrap();
    if before.get("workspaces").is_some() {
        for (name, version) in [("a", "1.0.0"), ("b", "1.2.3")] {
            let path = root.path().join("packages").join(name);
            fs::create_dir_all(&path).unwrap();
            fs::write(
                path.join("package.json"),
                json!({"name":name,"version":version}).to_string(),
            )
            .unwrap();
        }
    }
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root.path())
        .env("HOME", root.path())
        .env("USERPROFILE", root.path())
        .arg("pkg")
        .args(args)
        .output()
        .unwrap();
    let after = serde_json::from_slice(&fs::read(manifest).unwrap()).unwrap();
    if let Some(expected) = expected {
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim_end(), expected);
    } else {
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("EUSAGE"),
            "{out:?}"
        );
        assert_eq!(before, after);
    }
    after
}

#[test]
fn invalid_usage() {
    for args in [
        &[][..],
        &["set"],
        &["set", "key="],
        &["set", "=value"],
        &["delete"],
        &["delete", ""],
    ] {
        pkg(json!({"name":"foo"}), args, None);
    }
}
#[test]
fn fields() {
    pkg(
        json!({"name":"foo","version":"1.1.1"}),
        &["get", "name", "version"],
        Some("name = 'foo'\nversion = '1.1.1'"),
    );
    pkg(
        json!({"name":"foo"}),
        &["get", "name", "version", "dependencies"],
        Some("name = 'foo'"),
    );
    pkg(
        json!({"name":"foo","author":""}),
        &["get", "name", "author"],
        Some("name = 'foo'\nauthor = ''"),
    );
}
#[test]
fn arrays() {
    let manifest = json!({"name":"foo","version":"1.1.1","files":["index.js","cli.js"]});
    pkg(
        manifest.clone(),
        &["get", "files"],
        Some("[ 'index.js', 'cli.js' ]"),
    );
    pkg(manifest, &["get", "files[0]"], Some("index.js"));
}
#[test]
fn json_fields() {
    let doc = json!({"name":"foo","version":"1.1.1"});
    pkg(doc.clone(), &["get", "--json"], Some(&format!("{doc:#}")));
    pkg(
        doc,
        &["get", "--json", "name"],
        Some("{\n  \"name\": \"foo\"\n}"),
    );
}
#[test]
fn delete_one() {
    assert_eq!(
        pkg(
            json!({"name":"foo","version":"1.0.0"}),
            &["delete", "version"],
            Some("")
        ),
        json!({"name":"foo"})
    );
}
#[test]
fn workspace() {
    let doc = json!({"name":"root","version":"1.0.0","workspaces":["packages/*"]});
    pkg(
        doc.clone(),
        &["get", "--workspace", "packages/a", "name", "version"],
        Some("a name = 'a'\na version = '1.0.0'"),
    );
    pkg(
        doc,
        &["get", "--workspace", "packages/a", "version"],
        Some("a 1.0.0"),
    );
}
#[test]
fn fix() {
    assert_eq!(
        pkg(
            json!({"name":"foo ","version":"v1.1.1"}),
            &["fix"],
            Some("")
        ),
        json!({"name":"foo","version":"1.1.1"})
    );
}
