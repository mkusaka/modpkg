//! Manifest edits before reification, from Arborist's add-rm-pkg-deps.js.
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
            if kind == Peer && pkg["peerDependenciesMeta"][name]["optional"] == true {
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

/// Apply raw specs to normalized dependency maps. Reify later reconciles
/// saved ranges and removes temporary production copies of optional deps.
pub fn add(
    pkg: &mut Value,
    specs: &[(&str, &str)],
    requested: Option<SaveType>,
    bundle: bool,
) -> Vec<(&'static str, String)> {
    static ENGLISH: LazyLock<icu_collator::CollatorBorrowed<'static>> = LazyLock::new(|| {
        icu_collator::Collator::try_new(icu_locale_core::locale!("en").into(), Default::default())
            .expect("compiled English collation data")
    });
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
        if raw != "*" || pkg[key].get(name).is_none() {
            pkg[key][name] = raw.into();
        }
        if kind == Optional {
            pkg[Prod.section()][name] = pkg[key][name].clone();
        }
        if matches!(kind, Peer | PeerOptional) {
            let meta = "peerDependenciesMeta";
            if kind == PeerOptional || pkg[meta][name]["optional"] == true {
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
            names.sort_by(|a, b| ENGLISH.compare(a, b));
            let sorted: Vec<_> = names.into_iter().map(Value::from).collect();
            pkg["bundleDependencies"] = Value::Array(sorted);
        }
    }
    warnings
}
