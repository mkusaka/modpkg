//! npm/cli lib/utils/warn-workspace-allow-scripts.js.
use modpkg_arborist::{Node, Tree};
use std::path::Path;

fn warning(node: &Node, path: &Path) -> String {
    let name = node.package_name();
    let path = path.display();
    format!(
        "allowScripts in workspace {name} ({path}) is ignored. Move the field to the project root package.json."
    )
}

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
            warning(node, &path)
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
            ],
        );
        let mut messages = workspace_script_warnings(Some(&tree), root.path());
        messages.sort();
        let expected = ["a", "b", "d"].map(|name| {
            let path = root.path().join("packages").join(name);
            format!(
                "allowScripts in workspace {name} ({}) is ignored. Move the field to the project root package.json.",
                path.display()
            )
        });
        assert_eq!(messages, expected);
    }

    #[test]
    fn missing_name_distinguishes_workspace_membership_from_display() {
        let (root, tree) = fixture(
            json!({"name":"root","workspaces":["packages/*"]}),
            &[("packages/fallback-name", json!({"allowScripts":{"x":true}}))],
        );
        let node = tree.inventory.get("packages/fallback-name").unwrap();
        // Arborist Node.isWorkspace looks up the package name, not the
        // folder. A synthesized link does not supply that missing name.
        assert!(!tree.is_workspace(node));
        assert!(workspace_script_warnings(Some(&tree), root.path()).is_empty());

        // npm/cli 7acc3775 test/lib/utils/warn-workspace-allow-scripts.js
        // supplies isWorkspace: true on a mock without packageName.
        assert_eq!(
            warning(node, Path::new("/x")),
            "allowScripts in workspace fallback-name (/x) is ignored. Move the field to the project root package.json."
        );
    }
}
