//! Manifest edits before reification, from Arborist's add-rm-pkg-deps.js.
use crate::node::{optional_peer, truthy};
use serde_json::Value;
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SaveType {
    Dev,
    Optional,
    Prod,
    PeerOptional,
    Peer,
}
use SaveType::*;

impl std::str::FromStr for SaveType {
    type Err = crate::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "dev" => Ok(Dev),
            "optional" => Ok(Optional),
            "prod" => Ok(Prod),
            "peerOptional" => Ok(PeerOptional),
            "peer" => Ok(Peer),
            _ => Err(crate::Error::new(
                "EUSAGE",
                format!("Invalid saveType {value}"),
            )),
        }
    }
}

impl SaveType {
    pub fn section(self) -> &'static str {
        match self {
            Dev => "devDependencies",
            Optional => "optionalDependencies",
            Prod => "dependencies",
            PeerOptional | Peer => "peerDependencies",
        }
    }
}

pub fn infer(pkg: &Value, name: &str) -> SaveType {
    for kind in [Dev, Optional, Prod, Peer] {
        if pkg[kind.section()].get(name).is_some() {
            if kind == Peer && optional_peer(&pkg["peerDependenciesMeta"][name]) {
                return PeerOptional;
            }
            return kind;
        }
    }
    Prod
}

fn delete(pkg: &mut Value, key: &str, name: &str) -> bool {
    let Some(map) = pkg.get_mut(key).and_then(Value::as_object_mut) else {
        return false;
    };
    if map.shift_remove(name).is_none() {
        return false;
    }
    if map.is_empty() {
        pkg.as_object_mut().unwrap().shift_remove(key);
    }
    if key == Peer.section() {
        let meta = "peerDependenciesMeta";
        if let Some(entries) = pkg.get_mut(meta).and_then(Value::as_object_mut) {
            entries.shift_remove(name);
            if entries.is_empty() {
                pkg.as_object_mut().unwrap().shift_remove(meta);
            }
        }
    }
    true
}

pub fn rm(pkg: &mut Value, names: &[&str]) {
    for kind in [Dev, Optional, Prod, Peer] {
        for name in names {
            delete(pkg, kind.section(), name);
        }
    }
    let key = "bundleDependencies";
    if let Some(items) = pkg.get_mut(key).and_then(Value::as_array_mut) {
        items.retain(|v| v.as_str().is_none_or(|s| !names.contains(&s)));
        if items.is_empty() {
            pkg.as_object_mut().unwrap().shift_remove(key);
        }
    }
}

// npm initializes falsy declarations with an empty map before assigning
// a named property. serde_json only does this automatically for null.
fn ensure_map(value: &mut Value) {
    if !truthy(value) {
        *value = Value::Object(Default::default());
    }
}

/// npm uses English collation for dependency names and placement paths.
pub fn compare_names(a: &str, b: &str) -> std::cmp::Ordering {
    static ENGLISH: LazyLock<icu_collator::CollatorBorrowed<'static>> = LazyLock::new(|| {
        icu_collator::Collator::try_new(icu_locale_core::locale!("en").into(), Default::default())
            .expect("compiled English collation data")
    });
    ENGLISH.compare(a, b)
}

/// Apply raw specs to normalized dependency maps. Reify later reconciles
/// saved ranges and removes temporary production copies of optional deps.
pub fn add(
    pkg: &mut Value,
    specs: &[(&str, &str)],
    requested: Option<SaveType>,
    bundle: bool,
) -> Vec<(&'static str, String)> {
    let mut warnings = Vec::new();
    for &(name, raw) in specs {
        let kind = requested.unwrap_or_else(|| infer(pkg, name));
        let key = kind.section();
        let remove: &[SaveType] = match kind {
            Prod => &[Dev, Peer],
            Dev => &[Prod],
            Optional => &[Peer],
            Peer | PeerOptional => &[Prod, Optional],
        };
        for old in remove {
            let field = old.section();
            if delete(pkg, field, name) {
                let msg = format!("Removing {field}.{name} in favor of {key}.{name}");
                warnings.push(("idealTree", msg));
            }
        }
        ensure_map(&mut pkg[key]);
        if raw != "*" || pkg[key].get(name).is_none() {
            pkg[key][name] = raw.into();
        }
        if kind == Optional {
            ensure_map(&mut pkg[Prod.section()]);
            pkg[Prod.section()][name] = pkg[key][name].clone();
        }
        if matches!(kind, Peer | PeerOptional) {
            let meta = "peerDependenciesMeta";
            if kind == PeerOptional {
                ensure_map(&mut pkg[meta]);
                ensure_map(&mut pkg[meta][name]);
            }
            if kind == PeerOptional || optional_peer(&pkg[meta][name]) {
                pkg[meta][name]["optional"] = (kind == PeerOptional).into();
            }
            if pkg[Dev.section()].get(name).is_some() {
                pkg[Dev.section()][name] = pkg[key][name].clone();
            }
        } else if bundle {
            let mut names: indexmap::IndexSet<&str> = pkg["bundleDependencies"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            names.insert(name);
            names.sort_by(|a, b| compare_names(a, b));
            let sorted: Vec<_> = names.into_iter().map(Value::from).collect();
            pkg["bundleDependencies"] = Value::Array(sorted);
        }
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EdgeType, Node};
    use serde_json::json;

    #[test]
    fn peer_metadata_agrees_across_graph_and_manifest_edits() {
        for (flag, optional) in [
            (json!(true), true),
            (json!("false"), true),
            (json!(1), true),
            (json!([]), true),
            (json!({}), true),
            (json!(false), false),
            (json!(null), false),
            (json!(""), false),
            (json!(0), false),
        ] {
            let mut pkg = json!({
                "name": "project",
                "peerDependencies": { "lib": "*" },
                "peerDependenciesMeta": { "lib": { "optional": flag } }
            });
            let node = Node::new("", pkg.clone()).unwrap();
            let edge = if optional {
                EdgeType::PeerOptional
            } else {
                EdgeType::Peer
            };
            assert_eq!(node.edges_out["lib"].kind, edge, "{flag}");
            let save = if optional { PeerOptional } else { Peer };
            assert_eq!(infer(&pkg, "lib"), save);
            let warnings = add(&mut pkg, &[("lib", "*")], Some(Peer), false);
            assert!(warnings.is_empty());
            let expected = if optional { json!(false) } else { flag };
            assert_eq!(pkg["peerDependenciesMeta"]["lib"]["optional"], expected);
        }
    }
}
