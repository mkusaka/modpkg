//! workspaces/libnpmfund/test/index.js, with ordinary files in a fresh tree.
use modpkg_libnpmfund::read;
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

struct Project(PathBuf);
impl Project {
    fn new(name: &str, root: Value) -> Self {
        let path = std::env::temp_dir().join(format!("mod-fund-{name}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let result = Self(path);
        fs::create_dir(result.0.join("node_modules")).unwrap();
        result.write("", root);
        result
    }
    fn write(&self, dir: &str, pkg: Value) {
        let path = self.0.join(dir);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
#[test]
fn symlink_tree() {
    let project = Project::new(
        "links",
        json!({"name":"root","version":"1.0.0","dependencies":{"a":"file:./a"}}),
    );
    for (name, deps) in [
        ("a", json!({"b":"file:../b","c":"file:../c"})),
        ("b", Value::Null),
        ("c", json!({"d":"file:../d"})),
        ("d", Value::Null),
    ] {
        let mut pkg =
            json!({"name":name,"version":"1.0.0","funding":format!("http://example.com/{name}")});
        if !deps.is_null() {
            pkg["dependencies"] = deps;
        }
        project.write(name, pkg);
        std::os::unix::fs::symlink(
            format!("../{name}"),
            project.0.join("node_modules").join(name),
        )
        .unwrap();
    }
    assert_eq!(
        read(&project.0, false).unwrap(),
        json!({
            "name":"root","version":"1.0.0","length":4,"dependencies":{
                "a":{"funding":{"url":"http://example.com/a"},"version":"1.0.0","dependencies":{
                    "b":{"funding":{"url":"http://example.com/b"},"version":"1.0.0"},
                    "c":{"funding":{"url":"http://example.com/c"},"version":"1.0.0","dependencies":{
                        "d":{"funding":{"url":"http://example.com/d"},"version":"1.0.0"}
                    }}
                }}
            }
        })
    );
}

#[test]
fn no_args() {
    // The upstream case calls read({path}) on npm itself. Keep just the
    // pinned npm/cli dependency needed to prove the same positive count.
    let project = Project::new(
        "npm",
        json!({"name":"npm","version":"12.2.3","dependencies":{"chalk":"^5.6.2"}}),
    );
    project.write("node_modules/chalk",json!({"name":"chalk","version":"5.6.2","funding":"https://github.com/chalk/chalk?sponsor=1"}));
    let result = read(&project.0, false).unwrap();
    assert!(result["length"].as_u64().unwrap() > 0);
    assert_eq!(
        result["dependencies"]["chalk"]["funding"]["url"],
        "https://github.com/chalk/chalk?sponsor=1"
    );
}
