//! npm/cli lib/utils/allow-scripts-writer.js. The caller supplies trusted
//! identities from Arborist, never names claimed by an installed manifest.
use super::*;
use modpkg_arborist::script_allowed::version_from_tgz;
use modpkg_hosted_git_info::from_url;
use serde_json::Map;
#[derive(Default)]
pub(super) struct Subject {
    name: Option<String>,
    pin: Option<String>,
    sources: Vec<String>,
    root: PathBuf,
}

impl Subject {
    pub(super) fn from_node(node: &InstallScripts, root: &Path) -> Self {
        let mut sources = vec![node.key.clone()];
        if let Some(url) = &node.resolved {
            sources.push(url.clone());
        }
        Self::new(sources, Some(node.name.clone()), root.to_owned())
    }
    fn new(sources: Vec<String>, fallback: Option<String>, root: PathBuf) -> Self {
        let first = sources.first().map(String::as_str).unwrap_or("");
        let (name, pin) = if first.starts_with("git+")
            || first.starts_with("git:")
            || first.starts_with("github:")
        {
            let hosted = from_url(first);
            (
                hosted.as_ref().map(|h| h.render("shortcut", false, true)),
                hosted.as_ref().map(|h| h.render("shortcut", false, false)),
            )
        } else if first.starts_with("file:")
            || Path::new(first).is_absolute()
            || first.starts_with('/')
        {
            (Some(first.to_string()), Some(first.to_string()))
        } else if let Some((name, v)) = sources.iter().find_map(|s| version_from_tgz(s)) {
            let pin = format!("{name}@{v}");
            (Some(name), Some(pin))
        } else {
            (fallback, None)
        };
        Self {
            name,
            pin,
            sources,
            root,
        }
    }
    fn targets(&self, key: &str) -> bool {
        let Ok(p) = npa(key, &self.root) else {
            return false;
        };
        match p.kind {
            Kind::Version | Kind::Range | Kind::Tag => self.name.is_some() && p.name == self.name,
            Kind::Git => from_url(key).is_some_and(|git| {
                self.sources.iter().any(|s| {
                    from_url(s).is_some_and(|other| {
                        other.render("ssh", false, true) == git.render("ssh", false, true)
                    })
                })
            }),
            Kind::File | Kind::Directory | Kind::Remote => self.sources.iter().any(|s| {
                p.save_spec.as_ref() == Some(s)
                    || p.fetch_spec.as_ref() == Some(s)
                    || (p.kind != Kind::Remote
                        && p.fetch_spec
                            .as_ref()
                            .is_some_and(|file| s == &format!("file:{file}")))
            }),
            _ => false,
        }
    }
}

fn single_pin(key: &str) -> bool {
    npa(key, Path::new(".")).is_ok_and(|p| p.kind == Kind::Version)
}

#[derive(Default)]
pub(super) struct ResultSet {
    pub changes: Vec<Value>,
    pub warning: Option<String>,
}
impl ResultSet {
    fn record(&mut self, key: &str, change: &str) {
        self.changes.push(json!({"key":key,"change":change}));
    }
}

pub(super) fn write(
    policy: &mut Map<String, Value>,
    nodes: &[Subject],
    approve: bool,
    pin: bool,
) -> ResultSet {
    let mut out = ResultSet::default();
    let Some(first) = nodes.first() else {
        return out;
    };
    if approve {
        for node in nodes {
            for (key, value) in policy.iter() {
                if value != false || !node.targets(key) {
                    continue;
                }
                let name = first.name.as_deref().unwrap_or("this package");
                let bare = npa(key, Path::new(".")).is_ok_and(|p| {
                    p.kind == Kind::Tag
                        || p.kind == Kind::Range && matches!(p.raw_spec.as_str(), "" | "*")
                });
                out.warning = Some(if bare {
                    format!(
                        "{key} is denied; remove the entry from allowScripts to approve {name}."
                    )
                } else {
                    format!(
                        "{key} is a versioned deny; run `mod install-scripts deny {name}` to widen the deny to all versions of {name}, or remove the entry to approve {name}."
                    )
                });
                return out;
            }
        }
    }
    let Some(name) = first.name.as_deref() else {
        return out;
    };
    let missing = nodes.iter().any(|n| n.pin.is_none());
    if !approve || !pin || missing {
        policy.retain(|key, value| {
            if key != name && first.targets(key) && (!approve || (single_pin(key) && value == true))
            {
                if !approve || pin {
                    out.record(key, "removed-pinned-allow");
                }
                false
            } else {
                true
            }
        });
        if policy.get(name) != Some(&Value::Bool(approve)) {
            policy.insert(name.to_owned(), approve.into());
            out.record(name, "added");
        }
        if approve && pin && missing && !out.changes.is_empty() {
            out.warning = Some(format!(
                "{name}: approved by name (all versions) because its package-lock.json entry has no \"resolved\" URL, so mod can't pin a specific version. Run `mod install` to refresh the lockfile and enable pinning."
            ));
        }
        return out;
    }
    let mut keys = Vec::new();
    for key in nodes.iter().filter_map(|n| n.pin.as_deref()) {
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    policy.retain(|key, value| {
        if value == true && first.targets(key) && single_pin(key) && !keys.contains(&key.as_str()) {
            out.record(key, "removed-stale");
            false
        } else {
            true
        }
    });
    for key in &keys {
        if policy.get(*key) != Some(&Value::Bool(true)) {
            policy.insert((*key).to_string(), true.into());
            out.record(key, "added");
        }
    }
    if !keys.contains(&name) && policy.get(name) == Some(&Value::Bool(true)) {
        policy.shift_remove(name);
        out.record(name, "replaced-by-pin");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    // Calls captured from npm/cli test/lib/utils/allow-scripts-writer.js at
    // 7acc37758c66bd6c7fb04d80e21b61c2e886a71a, evaluated with npm 12.2.3.
    fn subject(value: &Value) -> Subject {
        let mut sources = Vec::new();
        if let Some(raw) = value["resolved"].as_str() {
            sources.push(raw.to_owned());
        } else if let Some(links) = value["linksIn"].as_array().filter(|v| !v.is_empty()) {
            sources.extend(
                links
                    .iter()
                    .filter_map(|l| l["resolved"].as_str().map(str::to_owned)),
            );
            if let Some(real) = value["realpath"].as_str() {
                sources.push(real.to_owned());
            }
        }
        let fallback = value["edgesIn"][0]["name"].as_str().map(str::to_owned);
        let root = value["root"]["path"]
            .as_str()
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap());
        Subject::new(sources, fallback, root)
    }
    fn expand(v: &mut Value) {
        match v {
            Value::Array(a) => a.iter_mut().for_each(expand),
            Value::Object(o) => o.values_mut().for_each(expand),
            Value::String(s) if s.contains("<cwd>") => {
                let cwd = std::env::current_dir().unwrap();
                // A diagnostic may contain a portable policy spec and an
                // absolute native path. Expand only the absolute path.
                for suffix in ["project/local.tgz", "project", "pkg.tgz", "local"] {
                    let native = cwd.join(suffix.replace('/', std::path::MAIN_SEPARATOR_STR));
                    *s = s.replace(&format!("<cwd>/{suffix}"), &native.to_string_lossy());
                }
                assert!(!s.contains("<cwd>"));
            }
            _ => (),
        }
    }
    #[test]
    fn git_prefix_is_a_valid_registry_name() {
        let item = Subject::new(
            vec![
                "git-utils".into(),
                "https://registry.npmjs.org/git-utils/-/git-utils-1.2.3.tgz".into(),
            ],
            None,
            PathBuf::new(),
        );
        assert_eq!(item.pin.as_deref(), Some("git-utils@1.2.3"));
    }

    #[test]
    fn upstream_writer() {
        let mut cases: Value =
            serde_json::from_str(include_str!("../../../tests/fixtures/script-writer.json"))
                .unwrap();
        expand(&mut cases);
        let mut failures = vec![];
        for case in cases.as_array().unwrap() {
            for op in case["ops"].as_array().unwrap() {
                let args = &op[1];
                let got = match op[0].as_str().unwrap() {
                    "nameKeyFor" => json!(subject(&args[0]).name),
                    "versionedKeyFor" => json!(subject(&args[0]).pin),
                    "isSingleVersionPin" => json!(single_pin(args[0].as_str().unwrap())),
                    "keyTargetsNode" => json!(subject(&args[1]).targets(args[0].as_str().unwrap())),
                    cmd @ ("applyApprovalForPackage" | "applyDenyForPackage") => {
                        let mut map = args[0].as_object().unwrap().clone();
                        let nodes = args[1]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(subject)
                            .collect::<Vec<_>>();
                        let res = write(
                            &mut map,
                            &nodes,
                            cmd == "applyApprovalForPackage",
                            args[2]["pin"].as_bool().unwrap_or(true),
                        );
                        let mut value = json!({"allowScripts":map,"changes":res.changes});
                        if let Some(w) = res.warning {
                            value["warning"] = w
                                .replace("mod install", "npm install")
                                .replace("mod can't", "npm can't")
                                .into();
                        }
                        value
                    }
                    _ => panic!("unhandled writer call"),
                };
                if case["line"] == 384 {
                    assert_eq!(
                        modpkg_arborist::script_allowed::is_script_allowed(
                            &json!({(got.as_str().unwrap()): true}),
                            args[0]["resolved"].as_str().unwrap(),
                            false
                        ),
                        Some(true)
                    );
                }
                if got != op[2] {
                    failures.push(format!(
                        "{} {} got {got}, expected {}",
                        case["line"], op[0], op[2]
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
