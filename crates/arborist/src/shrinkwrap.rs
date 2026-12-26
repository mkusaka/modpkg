//! Package table reader for lib/shrinkwrap.js.
use crate::Error;
use serde_json::{Map, Value};
use std::{fs, io::ErrorKind, path::Path};

#[derive(Debug)]
pub struct Shrinkwrap {
    pub version: u64,
    pub packages: Map<String, Value>,
}

impl Shrinkwrap {
    pub fn load(root: &Path) -> Result<Self, Error> {
        let bytes = fs::read(root.join("package-lock.json")).map_err(|err| match err.kind() {
            ErrorKind::NotFound => Error::new(
                "ENOLOCK",
                "loadVirtual requires existing package-lock.json file",
            ),
            _ => Error::new("EIO", err.to_string()),
        })?;
        let lock = serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
            .map_err(|err| Error::new("EJSONPARSE", err.to_string()))?;
        Self::from_json(lock)
    }

    pub fn from_json(mut data: Value) -> Result<Self, Error> {
        let version = data["lockfileVersion"].as_u64().unwrap_or(1);
        if !(2..=4).contains(&version) {
            return Err(Error::new(
                "ELOCKFILEVERSION",
                format!("Unsupported lockfileVersion {version}"),
            ));
        }
        let Some(Value::Object(packages)) = data.as_object_mut().and_then(|o| o.remove("packages"))
        else {
            return Err(Error::new("EINVALIDLOCK", "expected a packages object"));
        };
        Ok(Self { version, packages })
    }
}

// From lib/shrinkwrap.js pkgMetaKeys. Dependency flags are calculated from the graph.
const PACKAGE_FIELDS: &[&str] = &[
    "version",
    "dependencies",
    "peerDependencies",
    "peerDependenciesMeta",
    "optionalDependencies",
    "bundleDependencies",
    "acceptDependencies",
    "funding",
    "engines",
    "os",
    "cpu",
    "libc",
    "_integrity",
    "license",
    "hasInstallScript",
    "bin",
    "deprecated",
    "workspaces",
];

fn meaningful(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Object(map) => !map.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::String(text) => !text.is_empty(),
        Value::Number(num) => num.as_f64() != Some(0.0),
    }
}

impl Shrinkwrap {
    pub fn meta_from_node(node: &crate::Node, flags: crate::Flags) -> Result<Value, Error> {
        if let Some(target) = &node.target {
            return Ok(serde_json::json!({"resolved":target,"link":true}));
        }
        let pkg = &node.package;
        for key in [
            "patched",
            "packageExtensionsApplied",
            "npmExtensionApplied",
            "patchedDependencies",
            "packageExtensions",
        ] {
            if meaningful(&pkg[key]) {
                return Err(Error::new(
                    "ELOCKFILEVERSION",
                    format!("{key} requires lockfile v4"),
                ));
            }
        }
        let mut meta = Map::new();
        if !node.package_name().is_empty()
            && (node.location.is_empty() || node.package_name() != node.name)
        {
            meta.insert("name".to_owned(), node.package_name().into());
        }
        for &key in PACKAGE_FIELDS {
            let value = if key == "license" && pkg[key]["type"].is_string() {
                &pkg[key]["type"]
            } else {
                &pkg[key]
            };
            if meaningful(value) {
                meta.insert(key.trim_start_matches('_').into(), value.clone());
            }
        }
        if node.is_top() && pkg["devDependencies"].is_object() {
            meta.insert("devDependencies".into(), pkg["devDependencies"].clone());
        }
        for key in ["integrity", "inBundle", "resolved"] {
            if meaningful(&pkg[key]) {
                meta.insert(key.into(), pkg[key].clone());
            }
        }
        if ["install", "preinstall", "postinstall"]
            .iter()
            .any(|key| pkg["scripts"][key].is_string())
        {
            meta.insert("hasInstallScript".into(), true.into());
        }
        if flags.extraneous {
            meta.insert("extraneous".into(), true.into());
        } else {
            for (field, flag) in [
                ("peer", flags.peer),
                ("dev", flags.dev),
                ("optional", flags.optional),
                (
                    "devOptional",
                    flags.dev_optional && !flags.dev && !flags.optional,
                ),
            ] {
                if flag {
                    meta.insert(field.into(), true.into());
                }
            }
        }
        meta.sort_keys();
        let mut sorted = Map::new();
        for key in ["name", "version", "resolved", "integrity"] {
            if let Some(value) = meta.shift_remove(key) {
                sorted.insert(key.into(), value);
            }
        }
        sorted.extend(meta);
        Ok(Value::Object(sorted))
    }
}

impl crate::Tree {
    /// Produce a new v3 package table. Does not rewrite an existing lockfile.
    pub fn lockfile_v3(&self) -> Result<Value, Error> {
        let root = self
            .root()
            .ok_or_else(|| Error::new("EINVALIDLOCK", "Missing root"))?;
        let mut lock = Map::new();
        for key in ["name", "version"] {
            if meaningful(&root.package[key]) {
                lock.insert(key.into(), root.package[key].clone());
            }
        }
        lock.insert("lockfileVersion".into(), 3.into());
        lock.insert("requires".into(), true.into());
        let flags = self.calc_dep_flags(crate::Flags::default());
        let mut packages = Map::new();
        for (loc, node) in self.inventory.iter() {
            if let Some(err) = node.errors.first() {
                return Err(err.clone());
            }
            packages.insert(loc.into(), Shrinkwrap::meta_from_node(node, flags[loc])?);
        }
        packages.sort_keys();
        lock.insert("packages".into(), Value::Object(packages));
        Ok(Value::Object(lock))
    }
}
