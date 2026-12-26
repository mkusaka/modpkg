//! Frozen registry subset of reify. Stage a clean tree before replacing the old one.
use crate::{Arborist, Error, Flags, Node, Shrinkwrap, Tree};
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

fn io_error(error: io::Error) -> Error {
    Error::new("EIO", error.to_string())
}

fn read_manifest(dir: &Path) -> Result<Value, Error> {
    let bytes = fs::read(dir.join("package.json")).map_err(io_error)?;
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
        .map_err(|e| Error::new("EJSONPARSE", e.to_string()))
}

fn valid_part(part: &str) -> bool {
    !part.is_empty()
        && !part.starts_with('.')
        && !part.ends_with('.')
        && !part.eq_ignore_ascii_case("node_modules")
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b))
}

fn validate_location(location: &str, lock: &Shrinkwrap) -> Result<(), Error> {
    let mut parts = location.split('/').peekable();
    let mut parent = String::new();
    let invalid = || Error::new("EINVALIDLOCATION", location);
    while parts.peek().is_some() {
        if parts.next() != Some("node_modules") {
            return Err(invalid());
        }
        let mut name = parts.next().ok_or_else(invalid)?;
        let mut prefix = String::new();
        if let Some(scope) = name.strip_prefix('@') {
            if !valid_part(scope) {
                return Err(invalid());
            }
            prefix = format!("{name}/");
            name = parts.next().ok_or_else(invalid)?;
        }
        if !valid_part(name) {
            return Err(invalid());
        }
        parent = super::super::can_place_dep::child_location(&parent, &format!("{prefix}{name}"));
        if !lock.packages.contains_key(&parent) {
            return Err(invalid());
        }
    }
    Ok(())
}

fn check_supported(pkg: &Value, root: bool) -> Result<(), Error> {
    for key in [
        "workspaces",
        "overrides",
        "patchedDependencies",
        "packageExtensions",
        "peerDependencies",
        "optionalDependencies",
        "bundleDependencies",
        "bundledDependencies",
        "inBundle",
        "hasShrinkwrap",
        "hasInstallScript",
        "link",
        "os",
        "cpu",
        "libc",
        "gypfile",
    ] {
        if !pkg[key].is_null() && pkg[key] != false {
            return Err(Error::new(
                "ENOTSUP",
                format!("Unsupported install field: {key}"),
            ));
        }
    }
    if !root && !pkg["bin"].is_null() {
        return Err(Error::new("ENOTSUP", "Binary links are unsupported"));
    }
    for key in [
        "preinstall",
        "install",
        "postinstall",
        "prepublish",
        "preprepare",
        "prepare",
        "postprepare",
    ] {
        if !pkg["scripts"][key].is_null() {
            return Err(Error::new(
                "ENOTSUP",
                format!("Unsupported lifecycle script: {key}"),
            ));
        }
    }
    Ok(())
}

struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Arborist {
    pub fn frozen_tree(&self) -> Result<Tree, Error> {
        let lock = Shrinkwrap::load(&self.path)?;
        if lock.version > 3 {
            return Err(Error::new(
                "ENOTSUP",
                "Installation of lockfile v4 is unsupported",
            ));
        }
        let pkg = read_manifest(&self.path)?;
        check_supported(&pkg, true)?;
        let root = lock
            .packages
            .get("")
            .ok_or_else(|| Error::new("EUSAGE", "Lockfile has no root"))?;
        for key in ["dependencies", "devDependencies"] {
            if root[key] != pkg[key] {
                return Err(Error::new("EUSAGE", format!("Lockfile out of sync: {key}")));
            }
        }
        let mut paths = std::collections::HashSet::new();
        for (location, meta) in &lock.packages {
            check_supported(meta, location.is_empty())?;
            if location.is_empty() {
                continue;
            }
            validate_location(location, &lock)?;
            if !paths.insert(location.to_ascii_lowercase()) {
                return Err(Error::new(
                    "EINVALIDLOCATION",
                    format!("Case collision: {location}"),
                ));
            }
            if !meta["resolved"]
                .as_str()
                .is_some_and(|s| s.starts_with("https://") || s.starts_with("http://"))
                || !meta["integrity"].as_str().is_some_and(|s| !s.is_empty())
                || meta["version"].as_str().is_none()
            {
                return Err(Error::new(
                    "ENOTSUP",
                    format!("Expected registry metadata for {location}"),
                ));
            }
        }
        let tree = Self::load_from_shrinkwrap(lock, Some(pkg))?;
        let flags = tree.calc_dep_flags(Flags::default());
        for (location, node) in tree.inventory.iter() {
            if flags[location].extraneous {
                return Err(Error::new(
                    "EUSAGE",
                    format!("Extraneous lock entry: {location}"),
                ));
            }
            for edge in node.edges_out.values() {
                if !tree.edge_valid(edge) {
                    return Err(Error::new(
                        "EUSAGE",
                        format!(
                            "Missing or invalid {}@{} at {location}",
                            edge.name, edge.spec
                        ),
                    ));
                }
            }
        }
        Ok(tree)
    }

    /// The extractor must confine all archive writes to its empty destination,
    /// reject symlinks and verify integrity before returning success.
    pub fn reify(
        &self,
        mut extract: impl FnMut(&Node, &Path) -> Result<(), Error>,
    ) -> Result<Tree, Error> {
        let tree = self.frozen_tree()?;
        let path = self
            .path
            .join(format!(".modpkg-stage-{}", std::process::id()));
        fs::create_dir(&path).map_err(io_error)?;
        let stage = Stage(path);
        let modules = stage.0.join("node_modules");
        fs::create_dir(&modules).map_err(io_error)?;
        let mut nodes: Vec<_> = tree
            .inventory
            .iter()
            .filter(|(loc, _)| !loc.is_empty())
            .collect();
        nodes.sort_by_key(|(loc, _)| loc.matches('/').count());
        for (location, node) in nodes {
            let dest = stage.0.join(location);
            fs::create_dir_all(dest.parent().unwrap()).map_err(io_error)?;
            fs::create_dir(&dest).map_err(io_error)?;
            extract(node, &dest)?;
            let pkg = read_manifest(&dest)?;
            check_supported(&pkg, false)?;
            if pkg["name"] != node.package_name() || pkg["version"] != node.package["version"] {
                return Err(Error::new("EINVALIDPACKAGEDATA", location));
            }
            for entry in ["node_modules", "binding.gyp"] {
                if dest.join(entry).symlink_metadata().is_ok() {
                    return Err(Error::new(
                        "ENOTSUP",
                        format!("Unexpected {entry} at {location}"),
                    ));
                }
            }
        }
        let current = self.path.join("node_modules");
        let previous = self
            .path
            .join(format!(".modpkg-backup-{}", std::process::id()));
        if previous.symlink_metadata().is_ok() {
            return Err(Error::new("EEXIST", previous.display().to_string()));
        }
        let replace = match current.symlink_metadata() {
            Ok(meta) if meta.is_dir() => true,
            Ok(_) => {
                return Err(Error::new(
                    "EINVALIDLOCATION",
                    "node_modules must be a directory",
                ))
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => false,
            Err(err) => return Err(io_error(err)),
        };
        if replace {
            fs::rename(&current, &previous).map_err(io_error)?;
        }
        if let Err(err) = fs::rename(&modules, &current) {
            if replace {
                fs::rename(&previous, &current).map_err(|e| {
                    Error::new(
                        "EIO",
                        format!(
                            "Rollback failed: {e}. Previous tree at {}",
                            previous.display()
                        ),
                    )
                })?;
            }
            return Err(io_error(err));
        }
        if replace {
            fs::remove_dir_all(previous).map_err(io_error)?;
        }
        Ok(tree)
    }
}
