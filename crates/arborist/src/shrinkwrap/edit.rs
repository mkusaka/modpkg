//! npm's in-memory Shrinkwrap load/reset/commit path for editing metadata.
//! Install and ci use the strict reader instead. This editor retains the
//! existing legacy tree independently of the package table, as in npm's
//! commit without an attached Arborist tree.
use super::{legacy, Shrinkwrap};
use crate::{Error, Flags, Node};
use serde_json::{json, Value};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

pub struct LockfileEditor {
    pub filename: PathBuf,
    pub loaded_from_disk: bool,
    pub original_version: Option<u64>,
    pub ancient_lockfile: bool,
    pub indent: String,
    newline: &'static str,
    hidden: bool,
    data: Value,
}

fn io_error(e: std::io::Error) -> Error {
    Error::new(
        if e.kind() == ErrorKind::NotFound {
            "ENOENT"
        } else {
            "EIO"
        },
        e.to_string(),
    )
}

impl LockfileEditor {
    /// Discover the target without reading the old contents.
    pub fn reset(root: &Path, hidden: bool) -> Result<Self, Error> {
        let root = std::path::absolute(root).map_err(io_error)?;
        let filename = root.join(if hidden {
            "node_modules/.package-lock.json"
        } else {
            "package-lock.json"
        });
        Ok(Self {
            loaded_from_disk: filename.is_file(),
            filename,
            original_version: Some(3),
            ancient_lockfile: false,
            indent: String::new(),
            newline: "\n",
            hidden,
            data: json!({"lockfileVersion":3,"requires":true,"packages":{},"dependencies":{}}),
        })
    }

    /// Missing or unparsable public files open as empty metadata. Never
    /// discard a newer version or silently downgrade a protected graph.
    pub fn load(root: &Path) -> Result<Self, Error> {
        let mut editor = Self::reset(root, false)?;
        editor.original_version = None;
        if editor.filename.is_symlink() {
            return Err(Error::new(
                "EINVALIDLOCK",
                "Refusing to open symlinked lockfile",
            ));
        }
        if !editor.loaded_from_disk {
            return Ok(editor);
        }
        let text = fs::read_to_string(&editor.filename).map_err(io_error)?;
        let Ok(Value::Object(mut obj)) = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        else {
            editor.loaded_from_disk = false;
            return Ok(editor);
        };
        if let Some(value) = obj.get("lockfileVersion") {
            let version = value
                .as_u64()
                .filter(|v| (1..=4).contains(v))
                .ok_or_else(|| Error::new("ELOCKFILEVERSION", "Unsupported lockfileVersion"))?;
            editor.original_version = Some(version);
        }
        editor.ancient_lockfile = editor.original_version.unwrap_or_default() < 2
            && obj.get("requires") != Some(&Value::Bool(true));
        if !obj.contains_key("packages") && obj.contains_key("dependencies") {
            let mut packages = legacy::migrate(&Value::Object(obj.clone()))?;
            let path = root.join("package.json");
            if path.is_symlink() {
                return Err(Error::new(
                    "EINVALIDLOCK",
                    "Refusing to open a symlinked manifest",
                ));
            }
            if let Ok(pkg) = fs::read(path) {
                if let Ok(manifest) = serde_json::from_slice(&pkg) {
                    let node = Node::new("", manifest)?;
                    packages.insert(
                        String::new(),
                        Shrinkwrap::meta_from_node(&node, Flags::default())?,
                    );
                }
            }
            obj.insert("packages".into(), Value::Object(packages));
        }
        for key in ["packages", "dependencies"] {
            if !obj.entry(key).or_insert_with(|| json!({})).is_object() {
                return Err(Error::new("EINVALIDLOCK", format!("Invalid {key} table")));
            }
        }
        obj.insert("requires".into(), true.into());
        obj.insert(
            "lockfileVersion".into(),
            editor
                .original_version
                .filter(|v| *v > 1)
                .unwrap_or(3)
                .into(),
        );
        editor.indent = Shrinkwrap::detect_indent(&text)
            .unwrap_or_default()
            .to_owned();
        if text.contains("\r\n") {
            editor.newline = "\r\n";
        }
        editor.data = Value::Object(obj);
        Ok(editor)
    }

    pub fn clear(&mut self) {
        let version = self.data["lockfileVersion"].clone();
        self.original_version = version.as_u64();
        self.ancient_lockfile = false;
        self.data =
            json!({"lockfileVersion":version,"requires":true,"packages":{},"dependencies":{}});
    }

    pub fn data(&self) -> &Value {
        &self.data
    }

    pub fn add(&mut self, node: &Node, flags: Flags) -> Result<(), Error> {
        let meta = Shrinkwrap::meta_from_node(node, flags)?;
        if node.location.is_empty() {
            let name = if node.package_name().is_empty() {
                self.filename
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
            } else {
                node.package_name()
            };
            if !name.is_empty() {
                self.data["name"] = name.into();
            }
            if let Some(version) = &node.version {
                self.data["version"] = version.clone().into();
            }
            if meta == json!({}) {
                return Ok(());
            }
        }
        self.data["packages"][&node.location] = meta;
        Ok(())
    }

    pub fn delete(&mut self, location: &str) {
        self.data["packages"]
            .as_object_mut()
            .unwrap()
            .shift_remove(location);
        if let Some(path) = location.strip_prefix("node_modules/") {
            let (parent, name) = path.rsplit_once("/node_modules/").unwrap_or(("", path));
            let mut entry = &mut self.data;
            if !parent.is_empty() {
                for part in parent.split("/node_modules/") {
                    let Some(next) = entry
                        .get_mut("dependencies")
                        .and_then(|deps| deps.get_mut(part))
                    else {
                        return;
                    };
                    entry = next;
                }
            }
            if let Some(deps) = entry.get_mut("dependencies").and_then(Value::as_object_mut) {
                deps.shift_remove(name);
            }
        }
    }

    pub fn commit(&self, version: Option<u64>) -> Result<Value, Error> {
        let mut data = self.data.clone();
        let mut version = version.unwrap_or_else(|| data["lockfileVersion"].as_u64().unwrap());
        if !(1..=4).contains(&version) {
            return Err(Error::new("ELOCKFILEVERSION", "Invalid lockfileVersion"));
        }
        if self.hidden {
            version = 3;
            data["packages"].as_object_mut().unwrap().shift_remove("");
        } else if self.original_version == Some(4)
            || data["packages"].as_object().unwrap().values().any(|meta| {
                [
                    "patched",
                    "packageExtensionsHash",
                    "npmExtensionHash",
                    "packageExtensionsApplied",
                    "npmExtensionApplied",
                ]
                .iter()
                .any(|key| meta.get(*key).is_some())
            })
        {
            version = 4;
        }
        data["lockfileVersion"] = version.into();
        let obj = data.as_object_mut().unwrap();
        if version >= 3 {
            obj.shift_remove("dependencies");
        }
        if version == 1 {
            obj.shift_remove("packages");
        }
        Ok(data)
    }

    /// None uses the detected indentation, an empty string emits compact JSON.
    pub fn render(&self, version: Option<u64>, indent: Option<&str>) -> Result<String, Error> {
        let indent = indent.unwrap_or(if self.indent.is_empty() {
            "  "
        } else {
            &self.indent
        });
        if !indent.bytes().all(|b| matches!(b, b' ' | b'\t')) {
            return Err(Error::new("EINVALIDFORMAT", "Expected spaces or tabs"));
        }
        Shrinkwrap::stringify(
            &self.commit(version)?,
            &indent[..indent.len().min(10)],
            self.newline,
            false,
        )
    }

    pub fn save(&self, version: Option<u64>, indent: Option<&str>) -> Result<(), Error> {
        let parent = self
            .filename
            .parent()
            .ok_or_else(|| Error::new("ENOENT", "Missing lockfile directory"))?;
        if self.hidden && !parent.is_dir() {
            return Ok(());
        }
        if self.filename.is_symlink() || (self.hidden && parent.is_symlink()) {
            return Err(Error::new(
                "EINVALIDLOCK",
                "Refusing to replace symlinked lockfile",
            ));
        }
        let text = self.render(version, indent)?;
        #[cfg(unix)]
        let mut builder = tempfile::Builder::new();
        #[cfg(not(unix))]
        let builder = tempfile::Builder::new();
        #[cfg(unix)]
        if !self.filename.exists() {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o666));
        }
        let mut tmp = builder.tempfile_in(parent).map_err(io_error)?;
        tmp.write_all(text.as_bytes()).map_err(io_error)?;
        if let Ok(meta) = self.filename.metadata() {
            tmp.as_file()
                .set_permissions(meta.permissions())
                .map_err(io_error)?;
        }
        tmp.persist(&self.filename).map_err(|e| io_error(e.error))?;
        Ok(())
    }
}
