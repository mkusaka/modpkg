// Translations from test/arborist/load-actual.js.
use modpkg_arborist::Arborist;
use std::{fs, path::PathBuf};

struct Project(PathBuf);
impl Project {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("modpkg-{test}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn write(&self, path: &str, data: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn broken_json() {
    let dir = Project::new("broken");
    dir.write("package.json", "{\n  \"NOPE\"\n");
    let tree = Arborist::new(&dir.0).load_actual().unwrap();
    assert_eq!(tree.root().unwrap().errors[0].code, "EJSONPARSE");
}

#[test]
fn missing_json_does_not_obscure_deeper_errors() {
    let dir = Project::new("empty");
    dir.write("node_modules/foo/package.json", "{\n");
    let tree = Arborist::new(&dir.0).load_actual().unwrap();
    assert_eq!(tree.root().unwrap().errors[0].code, "ENOENT");
    assert_eq!(
        tree.inventory.get("node_modules/foo").unwrap().errors[0].code,
        "EJSONPARSE"
    );
}

#[test]
fn missing_folder() {
    let error = Arborist::new("tests/does-not-exist")
        .load_actual()
        .unwrap_err();
    assert_eq!(error.code, "ENOENT");
}

#[cfg(unix)]
#[test]
fn missing_symlinks() {
    use std::os::unix::fs::symlink;
    let dir = Project::new("missing-links");
    let modules = dir.0.join("node_modules");
    fs::create_dir(&modules).unwrap();
    symlink("foo", modules.join("foo")).unwrap();
    symlink("missing", modules.join("bar")).unwrap();
    let tree = Arborist::new(&dir.0).load_actual().unwrap();
    assert_eq!(tree.inventory.iter().len(), 3);
    assert_eq!(
        tree.inventory.get("node_modules/foo").unwrap().errors[0].code,
        "ELOOP"
    );
    assert_eq!(
        tree.inventory.get("node_modules/bar").unwrap().errors[0].code,
        "ENOENT"
    );
}

#[test]
fn read_scopes_and_skip_hidden_directories() {
    let dir = Project::new("scopes");
    dir.write("package.json", r#"{"dependencies":{"@s/foo":"1"}}"#);
    dir.write("node_modules/@s/foo/package.json", r#"{"version":"1.0.0"}"#);
    dir.write("node_modules/.bin/package.json", "{}");
    let tree = Arborist::new(&dir.0).load_actual().unwrap();
    assert_eq!(tree.inventory.iter().len(), 2);
    assert!(tree.edge_valid(&tree.root().unwrap().edges_out["@s/foo"]));
}

#[test]
fn load_workspace_targets_even_if_links_not_present() {
    let dir = Project::new("workspaces");
    dir.write(
        "package.json",
        r#"{"workspaces":["packages/*"],"dependencies":{"wrappy":"1.0.0"}}"#,
    );
    for name in ["a", "b", "c"] {
        dir.write(
            &format!("packages/{name}/package.json"),
            &format!(r#"{{"name":"{name}","version":"1.2.3"}}"#),
        );
    }
    let tree = Arborist::new(&dir.0).load_actual().unwrap();
    assert_eq!(tree.inventory.iter().len(), 4);
    for name in ["a", "b", "c"] {
        assert_eq!(
            tree.inventory
                .get(&format!("packages/{name}"))
                .unwrap()
                .name,
            name
        );
        assert_eq!(
            tree.root().unwrap().edges_out[name].kind,
            modpkg_arborist::EdgeType::Workspace
        );
    }
}
