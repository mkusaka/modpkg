//! Dependency closure and pruning from lib/gather-dep-set.js.
use crate::{Edge, Tree};
use indexmap::IndexSet;

impl Tree {
    pub(crate) fn gather_dep_set(
        &self,
        mut deps: IndexSet<String>,
        filter: impl Fn(&Edge) -> bool,
    ) -> IndexSet<String> {
        let mut cursor = 0;
        while cursor < deps.len() {
            let node = &self.inventory.nodes[&deps[cursor]];
            for edge in node.edges_out.values().filter(|edge| filter(edge)) {
                if let Some(to) = &edge.to {
                    deps.insert(to.clone());
                }
            }
            cursor += 1;
        }
        loop {
            let mut changed = false;
            let mut cursor = 0;
            while cursor < deps.len() {
                let node = &self.inventory.nodes[&deps[cursor]];
                if node.edges_in.iter().any(|(from, name)| {
                    !deps.contains(from) && filter(&self.inventory.nodes[from].edges_out[name])
                }) {
                    deps.shift_remove_index(cursor);
                    changed = true;
                } else {
                    cursor += 1;
                }
            }
            if !changed {
                return deps;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    // npm/cli workspaces/arborist/test/gather-dep-set.js and TAP snapshots.
    #[test]
    fn dependency_closures() {
        let mut packages = json!({"":{"dependencies":{"a":"","b":"","c":""}}});
        for (name, deps) in [
            ("a", "x y"),
            ("x", "b"),
            ("y", "i"),
            ("b", "i j"),
            ("i", "j k"),
            ("j", "k"),
            ("k", ""),
            ("c", "r s"),
            ("r", "s t"),
            ("s", "t"),
            ("t", "missing"),
        ] {
            let mut pkg = json!({"name":name,"version":"1.0.0","dependencies":{}});
            for dep in deps.split_whitespace() {
                pkg["dependencies"][dep] = "".into();
            }
            packages[format!("node_modules/{name}")] = pkg;
        }
        let data = json!({"lockfileVersion":3,"packages":packages});
        let lock = Shrinkwrap::from_json(data).unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let location = |name: &str| format!("node_modules/{name}");
        let gather = |roots: &str, snapshot: &str| {
            let roots = roots.split_whitespace().map(location).collect();
            let mut set = tree.gather_dep_set(roots, |edge| {
                !edge.from.is_empty() && edge.to.as_deref() != Some("")
            });
            set.sort();
            let expected: Vec<_> = snapshot.split_whitespace().map(location).collect();
            assert_eq!(set.iter().cloned().collect::<Vec<_>>(), expected);
            set
        };
        let a = gather("a", "a b i j k x y");
        assert!(a.contains("node_modules/b"));
        assert!(!a.contains("node_modules/c"));
        assert!(a.contains("node_modules/x"));
        let ax = gather("a x", "a b i j k x y");
        assert!(ax.contains("node_modules/b"));
        assert!(!ax.contains("node_modules/c"));
        assert!(gather("b", "").is_empty());
        let c = gather("c", "c r s t");
        assert!(c.contains("node_modules/c"));
        assert!(!c.contains("node_modules/a"));
        assert!(!c.contains("node_modules/b"));
        assert!(!c.contains("node_modules/x"));
    }
}
