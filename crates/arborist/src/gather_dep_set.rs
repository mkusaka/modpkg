//! Dependency closure and pruning from lib/gather-dep-set.js.
use crate::{Edge, Tree};
use indexmap::IndexSet;

impl Tree {
    pub(crate) fn gather_dep_set(
        &self,
        deps: IndexSet<String>,
        filter: impl Fn(&Edge) -> bool,
    ) -> IndexSet<String> {
        self.gather_with_boundary(deps, 0, filter)
    }

    // The first boundary entries cannot be excluded. They are already in
    // the discovery set, so following edges back to them never adds work.
    pub(crate) fn gather_with_boundary(
        &self,
        mut deps: IndexSet<String>,
        boundary: usize,
        filter: impl Fn(&Edge) -> bool,
    ) -> IndexSet<String> {
        let mut cursor = 0;
        while cursor < deps.len() {
            let node = &self.inventory.nodes[&deps[cursor]];
            for edge in node.edges_out.values() {
                // A detached optional dependency can still satisfy the
                // filter. Only follow it if it remains in the inventory.
                let Some(to) = edge.to.as_ref() else {
                    continue;
                };
                if (boundary == 0 || !deps.contains(to))
                    && self.inventory.get(to).is_some()
                    && filter(edge)
                {
                    deps.insert(to.clone());
                }
            }
            cursor += 1;
        }
        // npm removes nodes with outside dependents until the set stops
        // shrinking. Each removal can affect only its outgoing neighbors.
        // Queue their indices and compact once to preserve discovery order.
        let mut queue = Vec::new();
        for (index, path) in deps.iter().enumerate().skip(boundary) {
            let node = &self.inventory.nodes[path];
            if self
                .live_incoming(node)
                .any(|(source, edge)| !deps.contains(&source.location) && filter(edge))
            {
                queue.push(index);
            }
        }
        if queue.is_empty() {
            return deps;
        }
        let mut excluded = vec![false; deps.len()];
        for &index in &queue {
            excluded[index] = true;
        }
        while let Some(index) = queue.pop() {
            let node = &self.inventory.nodes[&deps[index]];
            for edge in node.edges_out.values() {
                let target = edge.to.as_ref().and_then(|path| deps.get_index_of(path));
                let Some(target) = target else { continue };
                if target >= boundary && !excluded[target] && filter(edge) {
                    excluded[target] = true;
                    queue.push(target);
                }
            }
        }
        let mut flags = excluded.into_iter();
        deps.retain(|_| !flags.next().unwrap());
        deps
    }
}

#[cfg(test)]
mod tests {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    // Direct transcription of npm's repeated scan for differential testing.
    fn reference(
        tree: &crate::Tree,
        mut deps: indexmap::IndexSet<String>,
        filter: impl Fn(&crate::Edge) -> bool,
    ) -> (Vec<String>, usize) {
        let mut cursor = 0;
        while cursor < deps.len() {
            let node = &tree.inventory.nodes[&deps[cursor]];
            for edge in node.edges_out.values() {
                if let Some(to) = edge.to.as_ref().filter(|_| filter(edge)) {
                    deps.insert(to.clone());
                }
            }
            cursor += 1;
        }
        let mut visits = 0;
        loop {
            let before = deps.len();
            let mut i = 0;
            while i < deps.len() {
                visits += 1;
                let node = &tree.inventory.nodes[&deps[i]];
                if node.edges_in.iter().any(|(from, name)| {
                    !deps.contains(from) && filter(&tree.inventory.nodes[from].edges_out[name])
                }) {
                    deps.shift_remove_index(i);
                } else {
                    i += 1;
                }
            }
            if deps.is_empty() || deps.len() == before {
                return (deps.into_iter().collect(), visits);
            }
        }
    }

    // npm/cli 7acc3775 test/gather-dep-set.js "set with c only".
    // The unmet dependency of t is not passed to edgeFilter.
    #[test]
    fn missing_edges_do_not_reach_the_dependency_filter() {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"dependencies":{"c":"*"}},
                "node_modules/c":{"version":"1.0.0","dependencies":{"r":"*","s":"*"}},
                "node_modules/r":{"version":"1.0.0","dependencies":{"s":"*","t":"*"}},
                "node_modules/s":{"version":"1.0.0","dependencies":{"t":"*"}},
                "node_modules/t":{"version":"1.0.0","dependencies":{"missing":"*"}}
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let roots = indexmap::IndexSet::from(["node_modules/c".to_owned()]);
        let actual = tree.gather_dep_set(roots, |edge| {
            assert!(edge.to.is_some(), "{}", edge.name);
            !edge.from.is_empty()
        });
        let expected = ["c", "r", "s", "t"].map(|name| format!("node_modules/{name}"));
        assert_eq!(actual.into_iter().collect::<Vec<_>>(), expected);
    }

    #[test]
    fn shared_cycles_preserve_discovery_order_for_each_filter() {
        let packages = json!({
            "": {"dependencies":{"a":"*", "b":"*"}},
            "node_modules/a": {"version":"1.0.0","dependencies":{"s":"*", "z":"*"}},
            "node_modules/b": {"version":"1.0.0","dependencies":{"s":"*"}},
            "node_modules/s": {"version":"1.0.0","dependencies":{"t":"*"}},
            "node_modules/t": {"version":"1.0.0","dependencies":{"s":"*", "missing":"*"}},
            "node_modules/z": {"version":"1.0.0"}
        });
        let data = json!({"lockfileVersion":3,"packages":packages});
        let lock = Shrinkwrap::from_json(data).unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for mask in 0..32 {
            let roots: indexmap::IndexSet<_> = ["z", "t", "s", "b", "a"]
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, name)| format!("node_modules/{name}"))
                .collect();
            for ignore in ["", "s", "a", "t"] {
                let filter = |e: &crate::Edge| !e.from.is_empty() && e.name != ignore;
                let expected = reference(&tree, roots.clone(), filter).0;
                let actual = tree.gather_dep_set(roots.clone(), filter);
                assert_eq!(actual.into_iter().collect::<Vec<_>>(), expected);
            }
        }
    }

    #[test]
    fn reverse_chain_propagates_each_exclusion_once() {
        let mut packages = json!({"": {"dependencies":{"p0":"*"}}});
        let mut roots = indexmap::IndexSet::new();
        for i in (0..128).rev() {
            let path = format!("node_modules/p{i}");
            let mut pkg = json!({"version":"1.0.0"});
            if i < 127 {
                pkg["dependencies"] = json!({(format!("p{}", i + 1)):"*"});
            }
            packages[&path] = pkg;
            roots.insert(path);
        }
        let data = json!({"lockfileVersion":3,"packages":packages});
        let lock = Shrinkwrap::from_json(data).unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let (expected, visits) = reference(&tree, roots.clone(), |_| true);
        assert_eq!(visits, 8256);
        let filters = std::cell::Cell::new(0);
        let actual = tree.gather_dep_set(roots, |_| {
            filters.set(filters.get() + 1);
            true
        });
        assert!(expected.is_empty() && actual.is_empty());
        assert_eq!(filters.get(), 255);
    }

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
