//! Recognize only a validated installed subset of the same public ideal tree.
//! The ordinary prune path still owns unmanaged packages, changed manifests,
//! external links, bundled payloads and stale or missing cache files.
use modpkg_arborist::{Arborist, Flags, ReifyOptions, Shrinkwrap, Tree};
use std::io::ErrorKind;

pub(crate) fn restorable(
    arb: &Arborist,
    options: ReifyOptions<'_>,
    trusted_registry: impl Fn(&[String], &str) -> bool,
) -> Option<Tree> {
    let root = &arb.path;
    let modules = root.join("node_modules");
    if !modules.symlink_metadata().ok()?.is_dir()
        || !root
            .join("package-lock.json")
            .symlink_metadata()
            .ok()?
            .is_file()
        || !modules
            .join(".store")
            .symlink_metadata()
            .is_err_and(|e| e.kind() == ErrorKind::NotFound)
    {
        return None;
    }
    let actual = arb.load_actual_for_diff().ok()?;
    // The usual fully installed tree cannot have anything to restore. Skip
    // loading and comparing the complete public and hidden locks in that case.
    if !actual.inventory.iter().any(|(_, n)| {
        n.edges_out.values().any(|edge| {
            edge.to.is_none()
                && matches!(
                    edge.kind,
                    modpkg_arborist::EdgeType::Dev
                        | modpkg_arborist::EdgeType::Optional
                        | modpkg_arborist::EdgeType::Peer
                        | modpkg_arborist::EdgeType::PeerOptional
                )
        })
    }) {
        return None;
    }
    let trusted_cache = Shrinkwrap::load_hidden(root, &actual).ok()?;
    let ideal = arb.preview_frozen_tree(options).ok()?;
    let flags = ideal.calc_dep_flags(Flags::default());
    let omitted = ideal.inert(options).ok()?;
    for (location, node) in actual.inventory.iter() {
        let locked = ideal.inventory.get(location)?;
        if node.package_name() != locked.package_name()
            || node.version != locked.version
            || node.target != locked.target
        {
            return None;
        }
        if !node.is_top() && node.target.is_none() {
            let observed = trusted_cache.packages.get(location)?;
            if observed.get("resolved") != locked.package.get("resolved")
                || observed.get("integrity") != locked.package.get("integrity")
            {
                return None;
            }
        }
    }
    let mut restore = false;
    for (location, node) in ideal.inventory.iter() {
        let f = flags.get(location)?;
        if f.extraneous || ideal.is_archive_member(node) || location.starts_with("../") {
            return None;
        }
        if actual.inventory.get(location).is_none() && !omitted.contains(location) {
            if node.is_top()
                || node.target.is_some()
                || !(f.dev || f.optional || f.peer || f.dev_optional)
                || !node.package["integrity"]
                    .as_str()
                    .is_some_and(|pin| modpkg_ssri::Integrity::parse(pin).is_ok())
                || !node.package["resolved"]
                    .as_str()
                    .is_some_and(|url| trusted_registry(&ideal.registry_package_names(node), url))
            {
                return None;
            }
            restore = true;
        }
    }
    restore.then_some(ideal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn restoration_requires_a_matching_hidden_subset_and_checked_registry_source() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let nm = path.join("node_modules");
        fs::create_dir_all(nm.join("keep")).unwrap();
        let root = json!({"name":"host","version":"1.0.0","dependencies":{"keep":"1.0.0"},
            "devDependencies":{"tool":"1.0.0"}});
        let keep = json!({"version":"1.0.0","resolved":"https://registry.example/keep/-/keep.tgz",
            "integrity":modpkg_ssri::from_data(b"keep","sha512").unwrap().to_string()});
        let tool = json!({"version":"1.0.0","dev":true,"resolved":"https://registry.example/tool/-/tool.tgz",
            "integrity":modpkg_ssri::from_data(b"tool","sha512").unwrap().to_string()});
        let mut lock = json!({"name":"host","version":"1.0.0","lockfileVersion":3,
            "packages":{"":root,"node_modules/keep":keep,"node_modules/tool":tool}});
        let hidden = json!({"name":"host","version":"1.0.0","lockfileVersion":3,"packages":{"node_modules/keep":keep}});
        let public_path = path.join("package-lock.json");
        let hidden_path = nm.join(".package-lock.json");
        fs::write(path.join("package.json"), root.to_string()).unwrap();
        fs::write(
            nm.join("keep/package.json"),
            r#"{"name":"keep","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(&public_path, lock.to_string()).unwrap();
        fs::write(&hidden_path, hidden.to_string()).unwrap();
        let arb = Arborist::new(path);
        let options = ReifyOptions {
            ignore_scripts: true,
            ..Default::default()
        };
        let trusted = |names: &[String], url: &str| {
            names == ["tool"] && url == "https://registry.example/tool/-/tool.tgz"
        };
        assert!(restorable(&arb, options, trusted).is_some());
        assert!(restorable(&arb, options, |_, _| false).is_none());
        let omit = ReifyOptions {
            omit: Flags {
                dev: true,
                ..Default::default()
            },
            ..options
        };
        assert!(restorable(&arb, omit, trusted).is_none());
        lock["packages"]["node_modules/tool"]
            .as_object_mut()
            .unwrap()
            .remove("integrity");
        fs::write(&public_path, lock.to_string()).unwrap();
        assert!(restorable(&arb, options, trusted).is_none());
        lock["packages"]["node_modules/tool"] = tool;
        fs::write(&public_path, lock.to_string()).unwrap();
        fs::remove_file(&hidden_path).unwrap();
        assert!(restorable(&arb, options, trusted).is_none());
    }
}
