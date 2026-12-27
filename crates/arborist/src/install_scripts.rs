//! Read-only enumeration for install-scripts. Installed package metadata can
//! describe the commands, but must never supply a trusted policy identity.
use crate::{
    script_allowed::{is_script_allowed, version_from_tgz},
    Arborist, EdgeType, Error, Flags, Shrinkwrap,
};
use modpkg_npm_package_arg::{resolve, Kind};
use serde_json::{Map, Value};
use std::path::Path;

#[derive(Debug)]
pub struct InstallScripts {
    pub name: String,
    pub version: Option<String>,
    pub key: String,
    pub scripts: Map<String, Value>,
    pub resolved: Option<String>,
}

pub(crate) fn local_link_key(loc: &str, target: &str) -> String {
    format!("file:{}{target}", "../".repeat(loc.matches('/').count()))
}

impl InstallScripts {
    pub fn pin(&self) -> String {
        self.version.as_ref().map_or_else(
            || self.key.clone(),
            |version| format!("{}@{version}", self.key),
        )
    }
    pub fn decision(&self, policy: &Value) -> Option<bool> {
        if let Some(url) = &self.resolved {
            let decision = is_script_allowed(policy, url, self.version.is_some());
            if self.key.starts_with("file:") && self.key != *url {
                let local = policy.get(&self.key).and_then(Value::as_bool);
                if local == Some(false) || decision == Some(false) {
                    return Some(false);
                }
                return local.or(decision);
            }
            return decision;
        }
        omitted_decision(policy, &self.name)
    }
}

pub(crate) use crate::script_allowed::omitted_decision;

impl Arborist {
    pub fn install_scripts(&self) -> Result<Vec<InstallScripts>, Error> {
        self.collect_install_scripts(false)
    }
    pub fn review_install_scripts(&self) -> Result<Vec<InstallScripts>, Error> {
        self.collect_install_scripts(true)
    }
    fn collect_install_scripts(
        &self,
        include_locked_extras: bool,
    ) -> Result<Vec<InstallScripts>, Error> {
        let tree = self.load_actual()?;
        let flags = tree.calc_dep_flags(Flags::default());
        let lock = match Shrinkwrap::load(&self.path) {
            Ok(lock) => Some(lock),
            Err(e) if e.code == "ENOLOCK" => None,
            Err(e) => return Err(e),
        };
        let hidden = std::cell::OnceCell::new();
        let mut results = Vec::new();
        for (loc, node) in tree.inventory.iter() {
            if node.is_in_store()
                || !loc.starts_with("node_modules/")
                || (!include_locked_extras && flags[loc].extraneous)
                || node.package["inBundle"] == true
                || (!include_locked_extras && node.edges_in.is_empty())
            {
                continue;
            }
            if let Some(error) = node.errors.first() {
                return Err(error.clone());
            }
            let meta = lock.as_ref().and_then(|lock| lock.packages.get(loc));
            if meta.is_some_and(|pkg| pkg["inBundle"] == true) {
                continue;
            }
            let (name, version, key, resolved) = if let Some(target) = &node.target {
                let Some(edge) = tree.root().and_then(|root| root.edges_out.get(&node.name)) else {
                    continue;
                };
                if edge.kind == EdgeType::Workspace || target.is_empty() {
                    continue;
                }
                if target.starts_with("node_modules/") {
                    let Some(stored) = tree
                        .inventory
                        .get(target)
                        .filter(|n| n.is_in_store() && n.target.is_none())
                    else {
                        continue;
                    };
                    let spec = resolve(Some(&edge.name), &edge.spec, Path::new("."))
                        .map_err(|_| Error::new("EINVALIDSPEC", loc))?;
                    let source = spec.sub_spec.as_deref().unwrap_or(&spec);
                    let Some(name) = source.name.as_ref().filter(|name| {
                        matches!(source.kind, Kind::Tag | Kind::Version | Kind::Range)
                            && stored.name == **name
                    }) else {
                        continue;
                    };
                    // Only a current hidden lock can prove a store target's registry version.
                    let trusted = hidden
                        .get_or_init(|| Shrinkwrap::load_hidden(&self.path, &tree).ok())
                        .as_ref()
                        .and_then(|lock| lock.packages.get(target))
                        .and_then(|entry| entry["resolved"].as_str())
                        .and_then(|url| version_from_tgz(url).map(|pair| (url, pair)))
                        .filter(|(_, (real, v))| {
                            real == name && stored.version.as_deref() == Some(*v)
                        });
                    (
                        name.clone(),
                        trusted.as_ref().map(|(_, (_, v))| v.to_string()),
                        name.clone(),
                        trusted.map(|(url, _)| url.to_owned()),
                    )
                } else {
                    if !tree.edge_valid(edge) {
                        continue;
                    }
                    let spec = format!("file:{target}");
                    let key = local_link_key(loc, target);
                    (node.name.clone(), None, key, Some(spec))
                }
            } else if include_locked_extras && (flags[loc].extraneous || node.edges_in.is_empty()) {
                // Disk-only entries require a matching registry identity from the root lock.
                let Some(meta) = meta else { continue };
                let Some(url) = meta["resolved"].as_str() else {
                    continue;
                };
                let Some((name, version)) = version_from_tgz(url) else {
                    continue;
                };
                if meta["link"] == true
                    || name != node.name
                    || name != node.package_name()
                    || meta["version"] != version
                    || meta["version"] != node.package["version"]
                {
                    continue;
                }
                (
                    name.clone(),
                    Some(version.to_owned()),
                    name,
                    Some(url.to_owned()),
                )
            } else {
                let Some(meta) = meta else {
                    return Err(Error::new(
                        "EINVALIDLOCK",
                        format!("Missing trusted source for {loc}"),
                    ));
                };
                if meta["version"] != node.package["version"] || meta["link"] == true {
                    return Err(Error::new("ESTALE", loc));
                }
                let url = meta["resolved"].as_str();
                let (from, name) = &node.edges_in[0];
                let edge = &tree.inventory.nodes[from].edges_out[name];
                let spec = resolve(Some(name), &edge.spec, Path::new("."))
                    .map_err(|_| Error::new("EINVALIDSPEC", loc))?;
                let source = spec.sub_spec.as_deref().unwrap_or(&spec);
                match source.kind {
                    Kind::Range | Kind::Tag | Kind::Version => {
                        let Some(real) = source.name.clone() else {
                            continue;
                        };
                        if let Some(url) = url {
                            let Some((trusted, version)) = version_from_tgz(url) else {
                                return Err(Error::new(
                                    "EINVALIDLOCK",
                                    format!("Unknown registry identity at {loc}"),
                                ));
                            };
                            if real != trusted || meta["version"] != version {
                                return Err(Error::new("EINVALIDLOCK", loc));
                            }
                            (
                                real,
                                Some(version.to_owned()),
                                trusted,
                                Some(url.to_owned()),
                            )
                        } else {
                            (real.clone(), None, real, None)
                        }
                    }
                    Kind::File if from.is_empty() && tree.edge_valid(edge) => {
                        let Some(url) = url else { continue };
                        (name.clone(), None, url.to_owned(), Some(url.to_owned()))
                    }
                    _ => continue,
                }
            };
            let scripts = get_install_scripts(
                &node.package,
                resolved.as_deref(),
                Some(version.is_some() || resolved.is_none()),
                false,
                Some(&self.path.join(loc)),
            );
            results.push(InstallScripts {
                name,
                version,
                key,
                scripts,
                resolved,
            });
        }
        Ok(results)
    }
}

/// Enumerate scripts for review only. Never execute a script from disk
/// hydration or write it back into a lockfile node.
pub fn get_install_scripts(
    package: &Value,
    resolved: Option<&str>,
    registry: Option<bool>,
    has_install_script: bool,
    path: Option<&Path>,
) -> Map<String, Value> {
    let prepare =
        !registry.unwrap_or_else(|| resolved.is_none_or(|url| version_from_tgz(url).is_some()));
    let collect = |pkg: &Value| {
        let mut result = Map::new();
        for event in ["preinstall", "install", "postinstall", "prepare"] {
            if event == "prepare" && !prepare {
                continue;
            }
            if let Some(s) = pkg["scripts"][event].as_str().filter(|s| !s.is_empty()) {
                result.insert(event.to_owned(), s.into());
            }
        }
        result
    };
    let mut scripts = collect(package);
    let disk = std::cell::OnceCell::new();
    let installed = || {
        disk.get_or_init(|| {
            let file = path?.join("package.json");
            match file.symlink_metadata() {
                Ok(meta) if !meta.is_file() => return None,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    return None
                }
                _ => {}
            }
            Some(
                std::fs::read(file)
                    .ok()
                    .and_then(|v| serde_json::from_slice::<Value>(&v).ok()),
            )
        })
        .as_ref()
    };
    if !scripts.contains_key("preinstall")
        && !scripts.contains_key("install")
        && package["gypfile"] != false
        && path.is_some_and(|p| {
            p.join("binding.gyp")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
        })
        && (package["version"].as_str().is_none_or(str::is_empty)
            || installed().is_some_and(|pkg| {
                pkg.as_ref()
                    .is_none_or(|p| p["version"] == package["version"])
            }))
    {
        scripts.insert("install".into(), "node-gyp rebuild".into());
    }
    if scripts.is_empty() && has_install_script {
        if let Some(Some(pkg)) = installed() {
            scripts = collect(pkg)
        }
        if scripts.is_empty() {
            scripts.insert("install".into(), "(install scripts present)".into());
        }
    }
    scripts
}
