//! QuerySelectorItem and query execution from npm/cli lib/commands/query.js.
mod outdated;
use modpkg_arborist::{Arborist, EdgeType, Shrinkwrap, Tree};
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};
use std::{collections::HashMap, io::IsTerminal};

// load-virtual.js reads live package data for local links. Only enumerate
// workspaces found on disk under the project. Lockfile keys never become paths.
fn virtual_tree(root: &std::path::Path) -> Result<Tree, String> {
    if root.join("package-lock.json").is_symlink() || root.join("package.json").is_symlink() {
        return Err("EINVALIDLOCATION: symlinked project metadata".into());
    }
    let mut lock = Shrinkwrap::load(root).map_err(|_| {
        super::help::usage_error(
            "query",
            "A package-lock.json file is required in package-lock-only mode",
        )
    })?;
    let manifest = PackageJson::load(root).ok().map(|pkg| pkg.content);
    if let Some(pkg) = &manifest
        && pkg.get("workspaces").is_some()
    {
        let members =
            modpkg_map_workspaces::map_workspaces(pkg, root, &[]).map_err(|e| e.to_string())?;
        for path in members.values() {
            let loc = path
                .strip_prefix(root)
                .map_err(|_| "EINVALIDLOCATION: workspace outside project")?
                .to_string_lossy()
                .replace('\\', "/");
            if loc.is_empty()
                || !lock.packages.contains_key(&loc)
                || path.join("package.json").is_symlink()
            {
                continue;
            }
            let mut local = PackageJson::load(path)?;
            local.normalize()?;
            lock.packages.insert(loc, local.content);
        }
    }
    Arborist::load_from_shrinkwrap(lock, manifest).map_err(|e| e.to_string())
}

pub fn query(input: &[String], _json: bool) -> Result<i32, String> {
    let selection = super::workspaces::select_query(input)?;
    let mut strategy = None;
    let mut global = false;
    let mut prefix = None;
    let mut cli = std::collections::BTreeMap::new();
    let mut options = super::ls::InspectionOptions::default();
    let mut registry_flags = vec![];
    let mut selector = None;
    let mut args = selection.args.iter().peekable();
    while let Some(arg) = args.next() {
        // Global and location flags use query's registry-aware binding below.
        // Dependency filters are config inputs, not positional selectors.
        if super::ls::listing_option(arg, &mut args, &mut cli)?
            || (!arg.starts_with("--global=")
                && !arg.starts_with("--location=")
                && options.dependency(arg, &mut args, &mut cli, |arg| {
                    selector.get_or_insert(arg);
                })?)
        {
            continue;
        }
        let mut bind = |key: &str, value: String| -> Result<(), String> {
            if let Some(other) = modpkg_config::Config::conflicting_cli_option(key, &cli) {
                return Err(format!(
                    "Exit prior to config file resolving\ncause\n--{key} cannot be provided when using --{other}"
                ));
            }
            cli.insert(key.to_owned(), value);
            Ok(())
        };
        match arg.as_str() {
            "--color=always" => bind("color", "always".into())?,
            "--color" | "--color=true" | "--no-color=false" => bind("color", "true".into())?,
            "--no-color" | "--color=false" | "--no-color=true" => bind("color", "false".into())?,
            "-s" | "--silent" => registry_flags.push("--silent".into()),
            "--loglevel"
            | "--before"
            | "--min-release-age"
            | "--min-release-age-exclude"
            | "--registry" => {
                let value = args.next().ok_or("EUSAGE: missing option value")?;
                registry_flags.push(format!("{arg}={value}"));
            }
            s if s.starts_with("--loglevel=")
                || s.starts_with("--before=")
                || s.starts_with("--min-release-age=")
                || s.starts_with("--min-release-age-exclude=")
                || s.starts_with("--registry=")
                || matches!(s, "--offline" | "--prefer-offline") =>
            {
                registry_flags.push(s.to_string());
            }
            "--install-strategy" => {
                strategy = Some(
                    args.next()
                        .ok_or("EUSAGE: missing install strategy")?
                        .as_str(),
                )
            }
            s if s.starts_with("--install-strategy=") => {
                strategy = s.split_once('=').map(|(_, v)| v)
            }
            "--global" | "-g" | "--location=global" => {
                global = true;
                bind("global", "true".into())?;
            }
            "--global=false" | "--location=user" | "--location=project" => {
                registry_flags.push(arg.clone());
            }
            "--prefix" => prefix = Some(args.next().ok_or("EUSAGE: missing prefix")?.as_str()),
            s if s.starts_with("--prefix=") => prefix = Some(&s[9..]),
            "--" => {
                if selector.is_none() {
                    selector = args.next().map(String::as_str);
                }
                break;
            }
            "--json" | "--no-json" | "--json=true" | "--json=false" => (),
            flag if matches!(
                flag.split('=').next(),
                Some("--expect-results" | "--no-expect-results")
            ) =>
            {
                let (name, inline) = flag
                    .split_once('=')
                    .map_or((flag, None), |(k, v)| (k, Some(v)));
                let enabled = super::config::boolean_operand(inline, &mut args)?;
                let enabled = enabled != name.starts_with("--no-");
                bind("expect-results", enabled.to_string())?;
            }
            flag if flag == "--expect-result-count"
                || flag.starts_with("--expect-result-count=") =>
            {
                let value = flag
                    .split_once('=')
                    .map(|(_, v)| v)
                    .or_else(|| args.next().map(String::as_str))
                    .filter(|raw| modpkg_config::typed_field::number(raw).is_some())
                    .ok_or("EUSAGE: expected result count")?;
                bind("expect-result-count", value.to_owned())?;
            }
            _ if arg.starts_with('-') => {
                return Err("EUSAGE: query <selector>".into());
            }
            // Query.exec invokes #queryTree with args[0]. Continue parsing
            // options after extra positionals but keep the first selector.
            _ => {
                selector.get_or_insert(arg.as_str());
            }
        }
    }
    // Query passes args[0] through to Arborist. An absent selector is
    // an empty query, including the usual result-count checks.
    let selector = selector.unwrap_or_default();
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let project = selection
        .workspace_prefix
        .as_deref()
        .or_else(|| selection.targets.first().map(|(_, path)| path.as_path()))
        .unwrap_or(&cwd);
    let config = if registry_flags.is_empty() {
        modpkg_config::Config::load_with_cli(project, &cli).map_err(|e| e.to_string())?
    } else {
        super::ci::config_from_flags(&registry_flags, project, cli)?
    };
    selection.warn_inspection_config(&config);
    options.report(&config, input);
    let frozen = config.get("package-lock-only") == Some("true");
    let expected = config
        .get("expect-results")
        .and_then(|s| s.parse::<bool>().ok());
    let count = config
        .get("expect-result-count")
        .and_then(modpkg_config::typed_field::number)
        .and_then(|number| number.as_f64());
    let configured = selection.inspection_targets(input, &config)?;
    let selection = configured.as_ref().unwrap_or(&selection);
    selection.require_targets(input)?;
    let mut releases = outdated::Releases::default();
    global |= config.get("global") == Some("true") || config.get("location") == Some("global");
    let root = if global {
        if selection.workspace_prefix.is_some() {
            return Err("EUSAGE: Workspaces not supported for global packages".into());
        }
        let prefix = super::prefix::inspection_prefix(&config, prefix)?;
        if cfg!(windows) {
            prefix
        } else {
            prefix.join("lib")
        }
    } else if let Some(root) = &selection.workspace_prefix {
        root.clone()
    } else {
        // Lockfiles do not establish an npm prefix. Use the same package
        // selected for configuration, including --prefix and nested cwd.
        project.to_owned()
    };
    let global_tree = global || config.flat_global();
    let mut tree = if frozen {
        virtual_tree(&root)?
    } else if global_tree {
        super::prefix::inspection_tree(&Arborist::new(&root)).map_err(|e| e.to_string())?
    } else {
        Arborist::new(&root)
            .load_actual_force()
            .map_err(|e| e.to_string())?
    };
    // Children of a linked global root belong to the physical target.
    // Resolve only after loadActual so missing prefixes keep their lstat error.
    let root = if cfg!(unix) && global && !frozen {
        root.canonicalize().map_err(|e| e.to_string())?
    } else {
        root
    };
    let strategy = strategy.or_else(|| config.get("install-strategy"));
    if !global_tree && !frozen && strategy == Some("linked") {
        tree.synthesize_workspace_links()
            .map_err(|e| e.to_string())?;
    }
    // load-virtual resolves links after all regular packages. Reloading
    // live workspace manifests moves their outgoing edges to the end.
    let links: HashMap<_, _> = tree
        .inventory
        .iter()
        .enumerate()
        .filter_map(|(i, (_, node))| node.target.as_deref().map(|target| (target, i)))
        .collect();
    let workspace_root = tree
        .root()
        .is_some_and(|n| n.package.get("workspaces").is_some());
    let mut seen = HashMap::<String, (usize, u8)>::new();
    let mut values = vec![];
    for (workspace, path) in &selection.targets {
        let scope = if workspace.is_none() {
            String::new()
        } else {
            path.strip_prefix(&root)
                .map_err(|_| "EWORKSPACES: workspace outside project")?
                .to_string_lossy()
                .replace('\\', "/")
        };
        // Selection requires a workspace edge with an installed target.
        // A workspace existing only on disk is not part of the queried tree.
        if !scope.is_empty()
            && !tree.root().is_some_and(|root| {
                root.edges_out
                    .values()
                    .filter(|edge| edge.kind == modpkg_arborist::EdgeType::Workspace)
                    .filter_map(|edge| edge.to.as_deref().and_then(|loc| tree.inventory.get(loc)))
                    .any(|link| link.target.as_deref() == Some(scope.as_str()))
            })
        {
            continue;
        }
        for result in tree
            .query_with_providers_at(
                selector,
                &scope,
                Some(&root),
                |node| {
                    node.inspection_manifest(&root, frozen)
                        .map(std::borrow::Cow::Owned)
                        .map_err(|e| modpkg_arborist::Error::new("EINVALIDPACKAGEDATA", e))
                },
                |node, kind| releases.matches(&tree, node, kind, &config),
                |payload| {
                    if payload.as_object().is_none_or(|items| items.is_empty()) {
                        return Ok(json!({}));
                    }
                    let body = payload.to_string();
                    super::audit::request_bulk(&config, body.as_bytes())
                        .map_err(|e| modpkg_arborist::Error::new("EAUDIT", e))
                },
            )
            .map_err(|e| {
                // The selector parser reports syntax errors without an npm
                // code. Arborist still identifies them as selector failures.
                if e.code == "EQUERYTARGET"
                    || e.code == "EQUERYNOSELECTOR"
                        && (e.message.starts_with("Expected ") || e.message == "Unclosed quote")
                {
                    e.message
                } else {
                    e.to_string()
                }
            })?
        {
            let node = &result.node;
            let n = node
                .target
                .as_ref()
                .and_then(|t| tree.inventory.get(t))
                .unwrap_or(node);
            let real = &n.location;
            let mut item = if result.missing {
                n.package.clone()
            } else {
                n.inspection_manifest(&root, frozen)?
            };
            let id = format!(
                "{}@{}",
                n.package_name(),
                n.version.as_deref().unwrap_or_default()
            );
            if result.missing && n.version.is_some() && !n.package_name().is_empty() {
                item["_id"] = json!(id);
            }
            if n.errors.iter().any(|e| e.code == "ENOENT") {
                item.as_object_mut().unwrap().shift_remove("name");
            }
            item["pkgid"] = if real.is_empty() && !result.missing {
                json!(format!(
                    "{}@{}",
                    n.project_name(&root),
                    n.version.as_deref().unwrap_or_default()
                ))
            } else if !real.is_empty() && n.name != n.package_name() {
                json!(format!("{}@npm:{id}", n.name))
            } else {
                json!(id)
            };
            if !result.missing {
                let logical = if n.is_in_store() {
                    &node.location
                } else {
                    real
                };
                item["location"] = json!(logical);
                item["path"] = json!(super::prefix::node_path(&root, logical));
                item["realpath"] = json!(super::prefix::node_path(&root, real));
            } else {
                item["path"] = Value::Null;
                item["realpath"] = Value::Null;
            }
            item["resolved"] = n.package["resolved"].clone();
            let mut incoming = n
                .edges_in
                .iter()
                .map(|(p, _)| p.as_str())
                .collect::<Vec<_>>();
            if frozen {
                incoming.sort_by_key(|p| links.get(p));
            } else {
                // loadActual reads children by directory before the workspace
                // pass, which reloads the root edges ahead of workspace edges.
                incoming.sort_unstable();
                incoming.sort_by_key(|p| {
                    if p.is_empty() {
                        return if workspace_root {
                            (2, 0, false)
                        } else {
                            (0, 0, false)
                        };
                    }
                    if let Some(name) = p.strip_prefix("node_modules/") {
                        return (
                            1,
                            name.matches("/node_modules/").count(),
                            name.starts_with('@'),
                        );
                    }
                    (3, 0, false)
                });
            }
            item["from"] = json!(incoming);
            // npm's loadDeps inserts workspace edges first, then ordinary
            // peers, optional peers, production, optional and dev edges.
            let mut outgoing = n.edges_out.values().collect::<Vec<_>>();
            outgoing.sort_by_key(|edge| match edge.kind {
                EdgeType::Workspace => 0,
                EdgeType::Peer => 1,
                EdgeType::PeerOptional => 2,
                EdgeType::Prod => 3,
                EdgeType::Optional => 4,
                EdgeType::Dev => 5,
            });
            item["to"] = json!(
                outgoing
                    .into_iter()
                    .filter_map(|edge| edge.to.as_ref())
                    .collect::<Vec<_>>()
            );
            item["dev"] = json!(result.missing || result.flags.dev);
            item["inBundle"] = json!(result.bundled);
            item["deduped"] = json!(false);
            item["overridden"] = json!(result.overridden);
            item["queryContext"] = if result.missing {
                json!({"missing":true})
            } else if let Some(advisories) = &result.advisories {
                json!({"advisories": advisories})
            } else {
                releases.context(node)
            };
            // Query.#queryTree only deduplicates physical locations.
            // Each queried workspace contributes its own root and missing
            // records, including to --expect-result-count.
            if result.missing || real.is_empty() {
                values.push(item);
                continue;
            }
            let key = real.clone();
            // Prefer the direct logical location, then a canonical store
            // node, then an internal consumer link. Preserve traversal order.
            let rank = if !node.location.contains("node_modules/.store/") {
                2
            } else if node.target.is_none() {
                1
            } else {
                0
            };
            if let Some((index, best)) = seen.get_mut(&key) {
                if rank > *best {
                    values[*index] = item;
                    *best = rank;
                }
            } else {
                seen.insert(key, (values.len(), rank));
                values.push(item);
            }
        }
    }
    values.iter_mut().for_each(super::pkg::normalize_projection);
    println!("{}", serde_json::to_string_pretty(&values).unwrap());
    let actual = values.len();
    let warn = |message: String| {
        if !matches!(config.get("loglevel"), Some("silent" | "error")) {
            let color = config.color_for_tty(std::io::stderr().is_terminal());
            let prefix = modpkg_cli::display::log_prefix("mod", "warn", "query", color);
            eprintln!("{prefix} {message}");
        }
    };
    if let Some(count) = count
        && expected.is_none()
        && count != actual as f64
    {
        let plural = if count == 1.0 { "" } else { "s" };
        let mut buffer = ryu_js::Buffer::new();
        let count = buffer.format_finite(count);
        warn(format!("Expected {count} result{plural}, got {actual}"));
        return Ok(1);
    }
    if expected == Some(values.is_empty()) {
        let no = if actual == 0 { "" } else { "no " };
        warn(format!("Expected {no}results, got {actual}"));
        return Ok(1);
    }
    Ok(0)
}
