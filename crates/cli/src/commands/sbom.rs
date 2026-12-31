//! Dependency selection and validation from npm/cli lib/commands/sbom.js.
mod cyclonedx;
mod spdx;
use crate::base_cmd::flags::{Definition, Parsed};
use modpkg_arborist::{Arborist, EdgeType, Flags, Node, Tree};
use modpkg_npm_package_arg::{Kind, npa, resolve, to_purl};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

struct Item<'a> {
    node: &'a Node,
    flags: Flags,
    location: &'a str,
    id: String,
    purl: String,
    license: Option<String>,
    hash: Option<(String, String)>,
    resolved: Option<String>,
}

impl Item<'_> {
    fn spdx_id(&self) -> String {
        format!(
            "SPDXRef-Package-{}-{}",
            self.node
                .package_name()
                .trim_start_matches('@')
                .replace('/', "."),
            self.node.version.as_deref().unwrap_or_default()
        )
    }
}

// Reports describe unique package IDs, but each physical source node owns
// its own set of outgoing relationships. Most sources need no extra data.
struct SpdxSource {
    item: usize,
    duplicate: Option<(Vec<(usize, EdgeType)>, bool)>,
}

struct Report<'a> {
    items: Vec<Item<'a>>,
    edges: Vec<Vec<(usize, EdgeType)>>,
    sources: Vec<SpdxSource>,
    package_type: String,
    timestamp: String,
    uuid: String,
    frozen: bool,
}

fn public_url(raw: &str) -> Option<String> {
    if raw.starts_with("file:") {
        return Some(raw.into());
    }
    let mut url = url::Url::parse(raw).ok()?;
    if !url.username().is_empty() || url.password().is_some() {
        url.set_password(None).ok()?;
        url.set_username("").ok()?;
    }
    if url.query().is_none() && !raw.contains('@') && !raw.contains(char::is_control) {
        return Some(raw.to_owned());
    }
    url.set_query(None);
    Some(url.to_string())
}

fn license(value: &Value) -> Option<&str> {
    value
        .as_str()
        .or_else(|| value["type"].as_str())
        .filter(|s| !s.is_empty())
}

fn package_url(mut purl: String, resolved: Option<&str>) -> String {
    if let Some(url) = resolved
        && npa(url, Path::new(".")).is_ok_and(|spec| spec.kind == Kind::Git)
    {
        purl.push_str("?vcs_url=");
        purl.extend(url::form_urlencoded::byte_serialize(url.as_bytes()));
    }
    purl
}

fn item<'a>(node: &'a Node, flags: Flags, location: &'a str) -> Result<Item<'a>, String> {
    let pkg = &node.package;
    let name = node.package_name();
    let version = node
        .version
        .as_deref()
        .ok_or_else(|| format!("EINVALIDPURLTYPE: missing version for {name}"))?;
    let spec = resolve(Some(name), version, Path::new(".")).map_err(|e| e.to_string())?;
    let resolved = pkg["resolved"].as_str().and_then(public_url);
    let purl = package_url(
        to_purl(&spec, None).map_err(|e| e.to_string())?,
        resolved.as_deref(),
    );
    let license = license(&pkg["license"]).map(str::to_owned).or_else(|| {
        let values = pkg["licenses"]
            .as_array()?
            .iter()
            .filter_map(license)
            .collect::<Vec<_>>();
        (!values.is_empty()).then(|| values.join(" OR "))
    });
    let hash = if let Some(sri) = pkg["integrity"].as_str() {
        let key = modpkg_ssri::Integrity::parse(sri).map_err(|e| e.to_string())?;
        let h = key.preferred();
        Some((
            h.algorithm.to_ascii_uppercase(),
            h.digest.iter().map(|n| format!("{n:02x}")).collect(),
        ))
    } else {
        None
    };
    Ok(Item {
        node,
        flags,
        location,
        id: format!("{name}@{version}"),
        purl,
        license,
        hash,
        resolved,
    })
}

fn uuid() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|v| format!("{v:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

fn collect<'a>(
    tree: &'a Tree,
    omit: Flags,
    workspaces: Option<&HashSet<String>>,
    disable: bool,
    package_type: String,
    frozen: bool,
) -> Result<Report<'a>, String> {
    let flags = tree.calc_dep_flags(Flags::default());
    // loadVirtual keeps the lock's Node flags only when its root declarations
    // still agree with the manifest. An actual tree or stale lock uses the
    // calculated flags instead. Never infer stored scope from membership alone.
    let use_lock_scope = frozen && !tree.flags_suspect(true).map_err(|e| e.to_string())?;
    let mut pending = vec![""];
    if workspaces.is_none() {
        pending.extend(
            tree.inventory
                .iter()
                .filter_map(|(loc, _)| flags[loc].extraneous.then_some(loc)),
        );
    }
    let mut nodes = BTreeMap::new();
    let mut problems = vec![];
    let mut links = BTreeMap::new();
    while let Some(loc) = pending.pop() {
        if nodes.contains_key(loc) {
            continue;
        }
        let Some(node) = tree.inventory.get(loc) else {
            continue;
        };
        if flags[loc].should_omit(omit) && !flags[loc].extraneous {
            continue;
        }
        if let Some(target) = node.target.as_deref() {
            if links.insert(loc, target).is_none() {
                pending.push(target)
            }
            continue;
        }
        nodes.insert(loc, node);
        for edge in node.edges_out.values() {
            let from = format!(
                "{}@{}",
                node.package_name(),
                node.version.as_deref().unwrap_or_default()
            );
            if edge.missing() {
                problems.push(format!(
                    "missing: {}@{}, required by {from}",
                    edge.name, edge.spec
                ));
            } else if let Some(to) = edge.to.as_deref() {
                if !tree.edge_valid(edge) {
                    let dep = tree.inventory.get(to).ok_or("Invalid dependency target")?;
                    problems.push(format!(
                        "invalid: {}@{}, {} required by {from}",
                        dep.package_name(),
                        dep.version.as_deref().unwrap_or_default(),
                        edge.spec
                    ));
                }
                if loc.is_empty()
                    && (disable && edge.kind == EdgeType::Workspace
                        || workspaces.is_some_and(|ws| !ws.contains(&edge.name)))
                {
                    continue;
                }
                pending.push(to);
            }
        }
    }
    if !problems.is_empty() {
        problems.sort();
        problems.dedup();
        return Err(format!("ESBOMPROBLEMS: {}", problems.join("\n")));
    }
    let mut items = vec![];
    let mut seen = BTreeMap::new();
    let mut indices = BTreeMap::new();
    let mut physical = Vec::with_capacity(nodes.len());
    for (loc, node) in nodes {
        let location = links
            .iter()
            .find_map(|(&key, &value)| (loc == value).then_some(key))
            .unwrap_or(loc);
        let mut display = flags[loc];
        if use_lock_scope && !loc.is_empty() {
            // @npmcli/arborist load-virtual.js:#loadNode sets devOptional for
            // dev, optional, and mixed lock entries. CycloneDX consumes that
            // value; it does not mean a dev-only entry should be omitted.
            let pkg = &node.package;
            display.optional = pkg["optional"] == true;
            display.dev_optional =
                display.optional || pkg["dev"] == true || pkg["devOptional"] == true;
        }
        let item = item(node, display, location)?;
        let next = items.len();
        let index = *seen.entry(item.id.clone()).or_insert_with(|| {
            items.push(item);
            items.len() - 1
        });
        indices.insert(loc, index);
        physical.push((index, (index != next).then_some((node, display.extraneous))));
    }
    if items.is_empty() {
        return Err("ESBOMPROBLEMS: missing project root".into());
    }
    let outgoing = |node: &Node| -> Vec<(usize, EdgeType)> {
        node.edges_out
            .values()
            .filter_map(|e| {
                let to = e.to.as_deref()?;
                indices
                    .get(links.get(to).copied().unwrap_or(to))
                    .map(|&index| (index, e.kind))
            })
            .collect()
    };
    let edges = items.iter().map(|item| outgoing(item.node)).collect();
    let sources = physical
        .into_iter()
        .map(|(item, duplicate)| SpdxSource {
            item,
            duplicate: duplicate.map(|(node, extraneous)| (outgoing(node), extraneous)),
        })
        .collect();
    let now = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now());
    Ok(Report {
        items,
        edges,
        sources,
        package_type,
        timestamp: now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        uuid: uuid()?,
        frozen,
    })
}

// Keep repeated omit/include lists in the CLI layer so config can apply
// source precedence and resolve include over omit before tree traversal.
fn dependency_settings(args: &mut Vec<String>) -> Result<BTreeMap<String, String>, String> {
    let mut cli = BTreeMap::<String, String>::new();
    let mut iter = std::mem::take(args).into_iter();
    while let Some(arg) = iter.next() {
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(key, value)| (key, Some(value)));
        if key == "--" {
            args.push(arg);
            args.extend(iter);
            break;
        }
        if !matches!(key, "--omit" | "--include") {
            args.push(arg);
            continue;
        }
        let value = inline
            .map(str::to_owned)
            .or_else(|| iter.next())
            .ok_or_else(|| format!("EUSAGE: missing value for {arg}"))?;
        if !matches!(
            (key, value.as_str()),
            (_, "dev" | "optional" | "peer") | ("--include", "prod")
        ) {
            return Err(format!("EUSAGE: unsupported sbom option {arg}"));
        }
        let list = cli.entry(key[2..].to_owned()).or_default();
        if !list.is_empty() {
            list.push(',');
        }
        list.push_str(&value);
    }
    Ok(cli)
}

pub fn sbom(args: &[String], _json: bool) -> Result<(), String> {
    let mut selection = super::workspaces::select(args)?;
    let cli = dependency_settings(&mut selection.args)?;
    let root = selection
        .workspace_prefix
        .as_ref()
        .or_else(|| selection.targets.first().map(|(_, path)| path))
        .ok_or("No project root")?;
    let cfg = modpkg_config::Config::load_with_cli(root, &cli).map_err(|e| e.to_string())?;
    let selection = selection
        .configured_targets(args, &cfg)?
        .unwrap_or(selection);
    let disable = !super::workspaces::configured(args, &cfg, selection.workspace_prefix.is_some())?;
    let definitions = [
        Definition {
            key: "sbom-type",
            last_wins: true,
            ..Default::default()
        },
        Definition {
            key: "sbom-format",
            last_wins: true,
            ..Default::default()
        },
    ];
    selection.dispatch(
        &definitions,
        |root, parsed| emit(root, parsed, disable, HashSet::new(), &cfg),
        |root, targets, parsed| {
            let names = targets.into_iter().filter_map(|(name, _)| name).collect();
            emit(root, parsed, disable, names, &cfg)
        },
    )
}

fn emit(
    root: std::path::PathBuf,
    parsed: Parsed,
    disable: bool,
    names: HashSet<String>,
    cfg: &modpkg_config::Config,
) -> Result<(), String> {
    let format = parsed.values["sbom-format"]
        .as_deref()
        .or_else(|| cfg.get("sbom-format"));
    let package_type = parsed.values["sbom-type"]
        .as_deref()
        .or_else(|| cfg.get("sbom-type"))
        .unwrap_or("library");
    if !matches!(package_type, "library" | "application" | "framework") {
        return Err("EUSAGE: unsupported sbom option --sbom-type".into());
    }
    let mut frozen = cfg.get("package-lock-only") == Some("true");
    let omit = Flags {
        dev: cfg.dependency_omitted("dev"),
        optional: cfg.dependency_omitted("optional"),
        peer: cfg.dependency_omitted("peer"),
        ..Flags::default()
    };
    let mut iter = parsed.rest.iter().peekable();
    while let Some(arg) = iter.next() {
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(key, value)| (key, Some(value)));
        if matches!(
            key,
            "--offline"
                | "--no-offline"
                | "--ignore-scripts"
                | "--no-ignore-scripts"
                | "--audit"
                | "--no-audit"
                | "--fund"
                | "--no-fund"
        ) {
            // npm accepts these shared Boolean configuration options. SBOM
            // only reads an actual or virtual tree: no fetching, lifecycle
            // scripts, audit requests, or funding reports are performed.
            super::config::boolean_operand(inline, &mut iter)?;
            continue;
        }
        if key == "--loglevel" {
            // The exit handler already reads loglevel. Validate the operand
            // using the same npm enum as config; it cannot change the SBOM.
            let value = inline
                .or_else(|| {
                    iter.next_if(|value| !value.starts_with('-'))
                        .map(String::as_str)
                })
                .ok_or("EUSAGE: missing --loglevel value")?;
            if !modpkg_config::typed_field::npm_choices("loglevel")
                .is_some_and(|choices| choices.contains(&value))
            {
                return Err("EUSAGE: expected a valid loglevel".into());
            }
            continue;
        }
        if matches!(key, "--package-lock-only" | "--no-package-lock-only") {
            let enabled = super::config::boolean_operand(inline, &mut iter)?;
            frozen = enabled == (key == "--package-lock-only");
            continue;
        }
        return Err(format!("EUSAGE: unsupported sbom option {arg}"));
    }
    let Some(format @ ("spdx" | "cyclonedx")) = format else {
        return Err("EUSAGE: Must specify --sbom-format flag with one of: cyclonedx, spdx.".into());
    };
    if frozen
        && ["package-lock.json", "npm-shrinkwrap.json"]
            .iter()
            .all(|f| matches!(root.join(f).try_exists(), Ok(false)))
    {
        return Err(
            "EUSAGE: A package-lock.json file is required in package-lock-only mode".into(),
        );
    }
    let arb = Arborist::new(root);
    let tree = if frozen {
        arb.load_virtual().map_err(|e| {
            format!("A package-lock.json file is required in package-lock-only mode: {e}")
        })?
    } else {
        arb.load_actual().map_err(|e| e.to_string())?
    };
    let report = collect(
        &tree,
        omit,
        (!names.is_empty()).then_some(&names),
        disable,
        package_type.into(),
        frozen,
    )?;
    let value = if format == "spdx" {
        spdx::output(&report)
    } else {
        cyclonedx::output(&report)
    };
    println!("{value:#}");
    Ok(())
}

#[cfg(test)]
mod upstream;
