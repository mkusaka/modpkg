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
