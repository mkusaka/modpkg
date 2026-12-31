//! Port of npm/cli lib/commands/outdated.js for local registry dependencies.
use crate::utils::error_message::terminal_lines;
use crate::utils::exit_handler::ExitHandler;
use modpkg_arborist::{Arborist, EdgeType, printable::compare_english};
use modpkg_config::typed_field::js_space;
use modpkg_npm_package_arg::resolve;
use modpkg_npm_pick_manifest::pick_manifest;
use modpkg_npm_registry_fetch::metadata::latest_packument;
use modpkg_pacote::registry::pick_options;
use serde_json::{Map, Value, json};
use std::io::IsTerminal;
use std::{collections::HashMap, path::Path};

struct Entry {
    name: String,
    at_wanted: bool,
    workspace: Option<String>,
    location: String,
    data: Value,
}
fn text<'a>(d: &'a Value, k: &str) -> &'a str {
    d[k].as_str().unwrap_or("")
}

// outdated.js passes stripVTControlCharacters(s).length to text-table.
// Exclude CSI sequences (including SGR) from padding only. The display
// layer must still escape unsafe controls before writing the actual cell.
fn width(s: &str) -> usize {
    use regex_automata::meta::Regex;
    use std::sync::LazyLock;
    static CSI: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:\x1b\[|\u{9b})[0-?]*[ -/]*[@-~]").expect("valid CSI expression")
    });
    let units = s.encode_utf16().count();
    if !s.contains(['\x1b', '\u{9b}']) {
        return units;
    }
    let hidden: usize = CSI
        .find_iter(s)
        .map(|m| s[m.range()].encode_utf16().count())
        .sum();
    units - hidden
}

fn table(rows: &[Entry], long: bool, color: bool) {
    let mut header = vec![
        "Package",
        "Current",
        "Wanted",
        "Latest",
        "Location",
        "Depended by",
    ];
    if long {
        header.extend(["Package Type", "Homepage", "Depended By Location"]);
    }
    let mut lines = vec![header.into_iter().map(|s| (s, 1)).collect::<Vec<_>>()];
    for row in rows {
        let d = &row.data;
        let current = text(d, "current");
        let wanted = text(d, "wanted");
        let mut line = vec![
            (row.name.as_str(), if row.at_wanted { 33 } else { 31 }),
            (
                if d["current"].is_null() {
                    "MISSING"
                } else {
                    current
                },
                0,
            ),
            (wanted, 36),
            (text(d, "latest"), 34),
            (row.location.as_str(), 0),
            row.workspace
                .as_deref()
                .map_or((text(d, "dependent"), 0), |id| (id, 34)),
        ];
        if long {
            line.extend([
                (text(d, "type"), 0),
                (text(d, "homepage"), 34),
                (text(d, "dependedByLocation"), 0),
            ]);
        }
        lines.push(line);
    }
    let mut widths = vec![0; lines[0].len()];
    for row in &lines {
        for (w, (s, _)) in widths.iter_mut().zip(row) {
            *w = (*w).max(width(s));
        }
    }
    for row in lines {
        let mut line = String::new();
        for (i, (s, style)) in row.into_iter().enumerate() {
            let pad = " ".repeat(widths[i] - width(s));
            let right = (1..=3).contains(&i);
            if right {
                line.push_str(&pad);
            }
            let safe = terminal_lines(s);
            match style {
                1 if color => line.push_str(&format!("\x1b[1m\x1b[4m{safe}\x1b[24m\x1b[22m")),
                0 => line.push_str(&safe),
                _ if color && !safe.is_empty() => {
                    line.push_str(&format!("\x1b[{style}m{safe}\x1b[39m"))
                }
                _ => line.push_str(&safe),
            }
            if !right {
                line.push_str(&pad);
            }
            line.push_str("  ");
        }
        println!("{}", line.trim_end_matches(js_space));
    }
}

fn output(
    mut rows: Vec<Entry>,
    json: bool,
    long: bool,
    parseable: bool,
    color: bool,
) -> Result<(), String> {
    if json {
        let mut result = Map::new();
        for row in rows {
            if let Some(old) = result.get_mut(&row.name) {
                if !old.is_array() {
                    *old = Value::Array(vec![old.take()]);
                }
                old.as_array_mut().unwrap().push(row.data);
            } else {
                result.insert(row.name, row.data);
            }
        }
        super::pkg::order_properties(&mut result);
        return crate::utils::exit_handler::print_json_object(result);
    }
    if rows.is_empty() {
        return Ok(());
    }
    // The table uses ?? for current, while parseable uses a truthiness
    // check before interpolation. Coerce only after the JSON branch.
    for row in &mut rows {
        let data = &mut row.data;
        if parseable && !super::ls::truthy(&data["current"]) {
            data["current"] = Value::Null;
        }
        for key in ["current", "homepage"] {
            if let Some(v) = data.get_mut(key)
                && !v.is_null()
                && !v.is_string()
            {
                *v = Value::String(modpkg_package_json::field_label(v)?.into_owned());
            }
        }
    }
    if !parseable {
        table(&rows, long, color);
        return Ok(());
    }
    for row in rows {
        let d = &row.data;
        let name = &row.name;
        let current = text(d, "current");
        let wanted = text(d, "wanted");
        let latest = text(d, "latest");
        let dependent = text(d, "dependent");
        let current = if d["current"].is_null() {
            "MISSING".into()
        } else {
            format!("{name}@{current}")
        };
        let mut line = format!(
            "{}:{name}@{wanted}:{current}:{name}@{latest}:{dependent}",
            text(d, "location")
        );
        if long {
            for k in ["type", "homepage", "dependedByLocation"] {
                line.push(':');
                line.push_str(text(d, k));
            }
        }
        println!("{}", terminal_lines(&line));
    }
    Ok(())
}

pub fn outdated(args: &[String], exit: &mut ExitHandler) -> Result<(), String> {
    let mut rest = vec![];
    let package_args = super::workspaces::package_args(args)?;
    let mut dependencies = std::collections::BTreeMap::<String, String>::new();
    let mut options = super::ls::InspectionOptions::default();
    let mut iter = package_args.iter().peekable();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            rest.push(arg.clone());
            rest.extend(iter.cloned());
            break;
        }
        let (key, inline) = match arg.split_once('=') {
            Some((key, value)) => (key, Some(value)),
            None => (arg.as_str(), None),
        };
        if key == "--min-release-age-exclude" {
            let value = inline
                .or_else(|| iter.next().map(String::as_str))
                .filter(|value| !value.is_empty())
                .ok_or("EUSAGE: missing option value")?;
            let list = dependencies
                .entry("min-release-age-exclude".into())
                .or_default();
            if !list.is_empty() {
                list.push(',');
            }
            list.push_str(value);
            continue;
        }
        // Like ls, bind inspection switches (including legacyPeerDeps)
        // and their operands before validating the registry flags. Outdated
        // still reads the installed tree on --package-lock-only.
        if super::ls::listing_option(arg, &mut iter, &mut dependencies, |arg| {
            rest.push(arg.to_owned())
        })? {
            continue;
        }
        if !matches!(key, "--global" | "--location")
            && options.dependency(arg, &mut iter, &mut dependencies, |arg| {
                rest.push(arg.to_owned())
            })?
        {
            continue;
        }
        match arg.as_str() {
            "-g" | "--location=global" => rest.push("--global".into()),
            _ => rest.push(arg.clone()),
        }
    }
    let (cfg, names) = super::config::parse_project_with_options(
        &rest,
        super::workspaces::explicit_switch(args),
        None,
        None,
        |_| true,
        dependencies,
    )?;
    exit.configure_output(&cfg);
    let json = exit.json;
    super::config::log_discovery(&cfg);
    options.report(&cfg, args)?;
    let selection = match super::workspaces::select_for_package(args, &cfg)? {
        Some(selection) => selection,
        None => super::workspaces::select(args)?,
    };
    let long = cfg.get("long") == Some("true");
    let parseable = cfg.get("parseable") == Some("true");
    let all = cfg.get("all") == Some("true");
    let scope = selection.inspection_scope(args, &cfg)?;
    let global = cfg.get("global") == Some("true") || cfg.get("location") == Some("global");
    let color = cfg.color_for_tty(std::io::stdout().is_terminal());
    let omit = ["dev", "optional", "peer", "prod"]
        .into_iter()
        .filter(|kind| cfg.dependency_omitted(kind))
        .collect::<Vec<_>>();
    let cwd = if global {
        if selection.workspace_prefix.is_some() {
            return Err("EUSAGE: Workspaces not supported for global packages".into());
        }
        let prefix = super::prefix::inspection_prefix(&cfg, None)?;
        if cfg!(windows) {
            prefix
        } else {
            prefix.join("lib")
        }
    } else {
        cfg.path(modpkg_config::Source::Project)
            .and_then(Path::parent)
            .ok_or("Missing project configuration path")?
            .to_owned()
    };
    let arborist =
        Arborist::new(&cwd).with_legacy_peer_deps(cfg.get("legacy-peer-deps") == Some("true"));
    let tree = if global || cfg.flat_global() {
        super::prefix::inspection_tree(&arborist)
    } else {
        arborist.load_actual()
    }
    .map_err(|e| e.to_string())?;
    // Arborist reads global children relative to the real store root.
    // Resolve only the root, retaining the spelling of linked children.
    // On Windows canonicalize would introduce verbatim path prefixes.
    #[cfg(unix)]
    let cwd = if global {
        let real = cwd.canonicalize().map_err(|e| e.to_string())?;
        // npm/cli load-actual.js returns a Link for an aliased global root.
        // Its children are empty. Only --all and named selectors consult
        // the inventory, which also contains the link target's children.
        if !all && names.is_empty() && real != cwd {
            output(Vec::new(), json, long, parseable, color)?;
            return Ok(());
        }
        real
    } else {
        cwd
    };
    // #getWorkspacesEdges follows installed links, not every top-level
    // directory loaded by Arborist. Named queries and --all still consult
    // the full inventory, including unlinked members and file: targets.
    let workspaces = tree
        .root()
        .into_iter()
        .flat_map(|root| root.edges_out.values())
        .filter(|edge| edge.kind == EdgeType::Workspace && edge.to.is_some())
        .filter_map(|edge| edge.spec.strip_prefix("file:"))
        .collect::<std::collections::HashSet<_>>();
    let selected = scope.outdated_dependencies(&tree);
    let flags = tree.calc_dep_flags(Default::default());
    let root_name = cwd
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let mut docs = HashMap::new();
    let mut rows = vec![];
    for (_, source) in tree.inventory.iter() {
        let workspace = !global && workspaces.contains(source.location.as_str());
        if !all && names.is_empty() && !source.location.is_empty() && !workspace {
            continue;
        }
        // outdated.js #trackEdge matches edge.from.target. Including root
        // dependencies adds their nodes, not the project node itself.
        let target = source.target.as_deref().unwrap_or(&source.location);
        if selected.as_ref().is_some_and(|set| !set.contains(target)) {
            continue;
        }
        // npm/cli outdated.js #getEdgesOut uses physical children for a
        // global install. load_global_actual already models the direct
        // children as wildcard edges. With --all, visit nested children
        // once, regardless of their parent manifest's declared ranges.
        // Named requests continue to use incoming dependency edges.
        let physical = global && all && names.is_empty() && !source.location.is_empty();
        let nested = if physical {
            if source.target.is_some()
                || !source.location.starts_with("node_modules/")
                || !source.location.contains("/node_modules/")
            {
                continue;
            }
            let flags = flags[source.location.as_str()];
            let kind = if flags.optional {
                EdgeType::Optional
            } else if flags.peer {
                EdgeType::Peer
            } else if flags.dev {
                EdgeType::Dev
            } else {
                EdgeType::Prod
            };
            Some((&source.name, "*", kind, Some(source)))
        } else {
            None
        };
        let declared = (!physical)
            .then_some(source.edges_out.values())
            .into_iter()
            .flatten()
            .filter(|edge| names.is_empty() || names.contains(&edge.name))
            .map(|edge| {
                let node = edge
                    .to
                    .as_deref()
                    .and_then(|location| tree.inventory.get(location));
                (&edge.name, edge.spec.as_str(), edge.kind, node)
            });
        for (name, request, edge_kind, node) in declared.chain(nested) {
            if node.is_none() && (edge_kind != EdgeType::Prod || !names.is_empty()) {
                continue;
            }
            let kind = match edge_kind {
                EdgeType::Optional | EdgeType::PeerOptional => "optional",
                EdgeType::Peer => "peer",
                EdgeType::Dev => "dev",
                _ => "prod",
            };
            if omit.iter().any(
                |value| match node.and_then(|n| flags.get(n.location.as_str())) {
                    None => *value == kind,
                    Some(f) => match *value {
                        "dev" => f.dev,
                        "optional" => f.optional,
                        "peer" => f.peer,
                        _ => false,
                    },
                },
            ) {
                continue;
            }
            let Ok(spec) = resolve(Some(name), request, Path::new(".")) else {
                continue;
            };
            if spec.registry != Some(true) {
                continue;
            }
            let target = spec.sub_spec.as_deref().unwrap_or(&spec);
            let Some(escaped) = &target.escaped_name else {
                continue;
            };
            let Some(target_name) = target.name.as_deref() else {
                continue;
            };
            let label = if spec.sub_spec.is_some() {
                request.replacen("npm", name, 1)
            } else {
                name.to_owned()
            };
            let url = format!(
                "{}/{}",
                cfg.registry_for(target_name).trim_end_matches('/'),
                escaped
            );
            let pack = docs
                .entry(url.clone())
                .or_insert_with(|| latest_packument(&url, &cfg));
            let pack = match pack {
                Ok(p) => p,
                Err(e) if e.starts_with("E403:") || e.starts_with("E404:") => continue,
                Err(e) => return Err(e.clone()),
            };
            let opts = pick_options(&cfg, target_name)?;
            let select = |s| pick_manifest(pack, s, &opts);
            let (wanted, latest) =
                match select(&target.raw_spec).and_then(|w| select("*").map(|l| (w, l))) {
                    Ok(pair) => pair,
                    Err(e) if matches!(e.code, "ETARGET" | "E403" | "E404") => continue,
                    Err(e) => return Err(e.to_string()),
                };
            let current = node.and_then(|n| n.package.get("version"));
            // #pretty compares the original values before text-table stringifies them.
            let at_wanted = current == Some(&wanted["version"]);
            if at_wanted
                && super::ls::truthy(&wanted["version"])
                && wanted["version"] == latest["version"]
            {
                continue;
            }
            let dependent = if global && (source.location.is_empty() || physical) {
                "global"
            } else if source.location.is_empty() {
                root_name
            } else {
                &source.name
            };
            let mut data = json!({});
            if let Some(v) = current {
                data["current"] = v.clone();
            }
            data["wanted"] = wanted["version"].clone();
            data["latest"] = latest["version"].clone();
            data["dependent"] = dependent.into();
            if let Some(n) = node {
                let path = super::prefix::node_path(&cwd, &n.location);
                data["location"] = path.display().to_string().into();
            }
            if long {
                data["type"] = if kind == "prod" {
                    "dependencies".into()
                } else {
                    format!("{kind}Dependencies").into()
                };
                if let Some(h) = pack.get("homepage") {
                    data["homepage"] = h.clone();
                }
                data["dependedByLocation"] =
                    if global && (source.location.is_empty() || physical) {
                        "global"
                    } else {
                        &source.location
                    }
                    .into();
            }
            rows.push(Entry {
                name: label,
                at_wanted,
                workspace: workspace.then(|| source.pkgid()),
                location: node.map_or_else(|| "-".into(), |n| n.location.clone()),
                data,
            });
        }
    }
    rows.sort_by(|a, b| {
        compare_english(&a.name, &b.name)
            .then_with(|| compare_english(text(&a.data, "dependent"), text(&b.data, "dependent")))
    });
    let has_updates = !rows.is_empty();
    output(rows, json, long, parseable, color)?;
    if has_updates {
        exit.status = 1;
    }
    Ok(())
}
