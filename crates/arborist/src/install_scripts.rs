//! Read-only enumeration for install-scripts. Installed package metadata can
//! describe the commands, but must never supply a trusted policy identity.
use crate::{
    script_allowed::{is_script_allowed, version_from_tgz},
    Arborist, EdgeType, Error, Flags, Shrinkwrap,
};
use modpkg_npm_package_arg::{npa, resolve, Kind};
use modpkg_run_script::{script_command, RunOptions};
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

impl InstallScripts {
    pub fn pin(&self) -> String {
        self.version.as_ref().map_or_else(
            || self.key.clone(),
            |version| format!("{}@{version}", self.key),
        )
    }
    pub fn decision(&self, policy: &Value) -> Option<bool> {
        if let Some(url) = &self.resolved {
            return is_script_allowed(policy, url, self.version.is_some());
        }
        omitted_decision(policy, &self.name)
    }
}

pub(crate) fn omitted_decision(policy: &Value, name: &str) -> Option<bool> {
    // No resolved URL means the incoming edge can identify only a name.
    // Unknown versions must not turn an exact deny into an approval.
    let mut result = None;
    for (key, value) in policy.as_object()? {
        let Ok(entry) = npa(key, Path::new(".")) else {
            continue;
        };
        if entry.name.as_deref() != Some(name) || !matches!(entry.kind, Kind::Range | Kind::Version)
        {
            continue;
        }
        if value == false {
            return Some(false);
        }
        if value == true && entry.fetch_spec.as_deref() == Some("*") {
            result = Some(true);
        }
    }
    result
}

impl Arborist {
    pub fn install_scripts(&self) -> Result<Vec<InstallScripts>, Error> {
        self.collect_install_scripts(false)
    }
    pub fn pending_install_scripts(&self) -> Result<Vec<InstallScripts>, Error> {
        self.collect_install_scripts(true)
    }
    fn collect_install_scripts(&self, listing: bool) -> Result<Vec<InstallScripts>, Error> {
        let tree = self.load_actual()?;
        let flags = tree.calc_dep_flags(Flags::default());
        let lock = match Shrinkwrap::load(&self.path) {
            Ok(lock) => Some(lock),
            Err(e) if e.code == "ENOLOCK" => None,
            Err(e) => return Err(e),
        };
        let mut results = Vec::new();
        for (loc, node) in tree.inventory.iter() {
            if !loc.starts_with("node_modules/")
                || (!listing && flags[loc].extraneous)
                || node.package["inBundle"] == true
                || (!listing && node.edges_in.is_empty())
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
                if edge.kind == EdgeType::Workspace
                    || !tree.edge_valid(edge)
                    || target.is_empty()
                    || target.starts_with("node_modules/")
                {
                    continue;
                }
                let spec = format!("file:{target}");
                (node.name.clone(), None, spec.clone(), Some(spec))
            } else if listing && (flags[loc].extraneous || node.edges_in.is_empty()) {
                // Disk-only packages can be displayed but never supply an approval key.
                let Some(meta) = meta else { continue };
                let Some(url) = meta["resolved"].as_str() else {
                    continue;
                };
                let Some((name, version)) = version_from_tgz(url) else {
                    continue;
                };
                if meta["link"] == true
                    || name != node.name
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
            let mut scripts = Map::new();
            for event in ["preinstall", "install", "postinstall", "prepare"] {
                if event == "prepare" && (version.is_some() || resolved.is_none()) {
                    continue;
                }
                let opts = RunOptions::new(&self.path.join(loc), event);
                if let Some(script) = script_command(&opts, &node.package) {
                    scripts.insert(event.into(), script.into());
                }
            }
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
