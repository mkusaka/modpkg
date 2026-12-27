//! npm/cli lib/utils/warn-workspace-allow-scripts.js.
use modpkg_arborist::Tree;
use std::path::Path;

pub fn workspace_script_warnings(tree: Option<&Tree>, root: &Path) -> Vec<String> {
    let Some(tree) = tree else { return Vec::new() };
    tree.inventory
        .iter()
        .filter(|(_, node)| {
            node.target.is_none()
                && node.package.get("allowScripts").is_some()
                && tree.is_workspace(node)
        })
        .map(|(location, node)| {
            let path = root.join(location.replace('/', std::path::MAIN_SEPARATOR_STR));
            let name = node.package_name();
            let path = path.display();
            format!("allowScripts in workspace {name} ({path}) is ignored. Move the field to the project root package.json.")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use modpkg_arborist::Arborist;
    use serde_json::{Value, json};
    use std::fs;

    fn fixture(project: Value, packages: &[(&str, Value)]) -> (tempfile::TempDir, Tree) {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("package.json"), project.to_string()).unwrap();
        for (path, pkg) in packages {
            let dir = root.path().join(path);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        }
        let mut tree = Arborist::new(root.path()).load_actual().unwrap();
        tree.synthesize_workspace_links().unwrap();
        (root, tree)
    }

    #[test]
    fn empty_and_missing() {
        let (root, tree) = fixture(json!({}), &[]);
        assert!(workspace_script_warnings(None, root.path()).is_empty());
        assert!(workspace_script_warnings(Some(&tree), root.path()).is_empty());
    }

    #[test]
    fn ignores_root_and_dependencies() {
        let (root, tree) = fixture(
            json!({"name":"root","allowScripts":{},"workspaces":["packages/*"]}),
            &[(
                "node_modules/dep",
                json!({"name":"dep","allowScripts":{"x":true}}),
            )],
        );
        assert!(tree.inventory.get("node_modules/dep").is_some());
        assert!(workspace_script_warnings(Some(&tree), root.path()).is_empty());
    }

    #[test]
    fn one_per_workspace_with_own_policy() {
        let (root, tree) = fixture(
            json!({"name":"root","workspaces":["packages/*"]}),
            &[
                ("packages/a", json!({"name":"a","allowScripts":{"x":true}})),
                ("packages/b", json!({"name":"b","allowScripts":{"y":false}})),
                ("packages/c", json!({"name":"c"})),
                ("packages/d", json!({"name":"d","allowScripts":{}})),
                ("packages/fallback-name", json!({"allowScripts":{"x":true}})),
            ],
        );
        let mut messages = workspace_script_warnings(Some(&tree), root.path());
        messages.sort();
        let expected=["a","b","d","fallback-name"].map(|name|format!("allowScripts in workspace {name} ({}) is ignored. Move the field to the project root package.json.",root.path().join("packages").join(name).display()));
        assert_eq!(messages, expected);
    }
}
