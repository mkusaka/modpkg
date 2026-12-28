//! Breadth-first listing from npm/cli lib/commands/ls.js.
use modpkg_arborist::{Arborist, EdgeType, Flags, Node};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::io::IsTerminal;

mod display;
mod metadata;
use super::prefix::node_path;
use display::{Display, id};

// npm sorts by pkgid using the English collator *before* claiming the
// first occurrence of a shared dependency. The separator is significant:
// "remark-gfm@1" precedes "remark@1", while "remarks@1" follows both.
fn package_order(name: &str) -> (Vec<u8>, Vec<bool>) {
    collation_key(name, Some(b'@'))
}

pub(super) fn name_order(name: &str) -> (Vec<u8>, Vec<bool>) {
    collation_key(name, None)
}

// Registry names use ASCII. Fold case at the primary level and compare
// lowercase before uppercase when the primary keys are equal.
fn collation_key(name: &str, separator: Option<u8>) -> (Vec<u8>, Vec<bool>) {
    let punctuation = br##" _-,;:!?.'"()[]{}@*/\&#%`^+<=>|~$"##;
    let primary = name
        .bytes()
        .chain(separator)
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                punctuation
                    .iter()
                    .position(|&p| p == c)
                    .map_or(c, |i| i as u8)
            }
        })
        .collect();
    let secondary = name.bytes().map(|c| c.is_ascii_uppercase()).collect();
    (primary, secondary)
}

struct Item<'a> {
    node: Option<&'a Node>,
    depth: usize,
    name: String,
    label: String,
    invalid_at: Option<usize>,
    description: &'a str,
    output: Value,
    include: bool,
    children: Vec<usize>,
}

// Arborist Link.resolved is relative to the link's containing directory.
fn link_resolved(location: &str, target: &str) -> String {
    let parent = location.rsplit_once('/').map_or("", |(p, _)| p);
    let mut from = parent.split('/').filter(|s| !s.is_empty()).peekable();
    let mut to = target.split('/').filter(|s| !s.is_empty()).peekable();
    while from.peek().is_some() && from.peek() == to.peek() {
        from.next();
        to.next();
    }
    format!(
        "file:{}",
        from.map(|_| "..").chain(to).collect::<Vec<_>>().join("/")
    )
}

// Both commands accept npm's dependency selectors. Only ls filters root
// edges. Explain always reports why a package is present on disk.
pub(super) fn dependency_option(
    arg: &str,
    iter: &mut std::iter::Peekable<std::slice::Iter<'_, String>>,
    cli: &mut BTreeMap<String, String>,
) -> Result<bool, String> {
    let Some(flag) = arg.strip_prefix("--") else {
        return Ok(false);
    };
    let (key, inline) = flag
        .split_once('=')
        .map_or((flag, None), |(k, v)| (k, Some(v)));
    if let ("global" | "location", Some(value)) = (key, inline) {
        cli.insert(key.into(), value.into());
        return Ok(true);
    }
    if matches!(key, "omit" | "include" | "only" | "also") {
        let value = inline
            .or_else(|| iter.next().map(String::as_str))
            .ok_or("EUSAGE: expected dependency type")?;
        if matches!(key, "only" | "also") {
            cli.insert(key.into(), value.into());
        } else {
            if !matches!(value, "dev" | "peer" | "optional" | "prod") {
                return Err("EUSAGE: unsupported dependency type".into());
            }
            let list = cli.entry(key.into()).or_default();
            if !list.is_empty() {
                list.push(',');
            }
            list.push_str(value);
        }
        return Ok(true);
    }
    let name = key.strip_prefix("no-").unwrap_or(key);
    if !matches!(name, "production" | "optional" | "dev" | "install-links") {
        return Ok(false);
    }
    let value = inline.or_else(|| {
        iter.next_if(|s| matches!(s.as_str(), "true" | "false"))
            .map(String::as_str)
    });
    let enabled = match value {
        None | Some("true") => true,
        Some("false") => false,
        _ => return Err(format!("EUSAGE: invalid boolean for --{key}")),
    };
    cli.insert(name.into(), (enabled != key.starts_with("no-")).to_string());
    Ok(true)
}

pub(super) fn inspection_option(
    arg: &str,
    iter: &mut std::iter::Peekable<std::slice::Iter<'_, String>>,
    cli: &mut BTreeMap<String, String>,
) -> bool {
    let (field, value) = match arg {
        "--silent" | "-s" => ("loglevel", "silent"),
        "--loglevel" => {
            let Some(value) = iter.next_if(|value| !value.starts_with('-')) else {
                return false;
            };
            ("loglevel", value.as_str())
        }
        _ if arg.starts_with("--loglevel=") => ("loglevel", &arg["--loglevel=".len()..]),
        "--json" | "--json=true" | "--no-json=false" => ("json", "true"),
        "--no-json" | "--json=false" | "--no-json=true" => ("json", "false"),
        "--color=always" => ("color", "always"),
        "--color" | "--color=true" | "--no-color=false" => ("color", "true"),
        "--no-color" | "--color=false" | "--no-color=true" => ("color", "false"),
        _ => return false,
    };
    cli.insert(field.into(), value.into());
    true
}

// npm parses these options for every inspection command. Only ls uses
// display and depth, query can also select the virtual tree, and explain
// always reads the installed tree, even with --package-lock-only.
pub(super) fn listing_option(
    arg: &str,
    iter: &mut std::iter::Peekable<std::slice::Iter<'_, String>>,
    cli: &mut BTreeMap<String, String>,
) -> Result<bool, String> {
    // --package is an npm exec option. On read-only tree commands it
    // consumes its value without adding a positional dependency filter.
    if arg == "--package" || arg.starts_with("--package=") {
        let package = arg
            .strip_prefix("--package=")
            .or_else(|| {
                iter.next_if(|value| value.as_str() != "--")
                    .map(String::as_str)
            })
            .unwrap_or("true");
        let list = cli.entry("package".into()).or_default();
        if !list.is_empty() {
            list.push_str("\n\n");
        }
        list.push_str(package);
        return Ok(true);
    }
    let flag = match arg {
        "-l" => "long",
        "-p" => "parseable",
        "-a" => "all",
        _ => {
            let Some(flag) = arg.strip_prefix("--") else {
                return Ok(false);
            };
            flag
        }
    };
    let (key, inline) = flag
        .split_once('=')
        .map_or((flag, None), |(k, v)| (k, Some(v)));
    if key == "depth" {
        if let Some(value) =
            inline.or_else(|| iter.next_if(|v| v.as_str() != "--").map(String::as_str))
            && parse_depth(value).is_ok()
        {
            cli.insert(key.into(), value.into());
        }
        return Ok(true);
    }
    let name = key.strip_prefix("no-").unwrap_or(key);
    if !matches!(
        name,
        "all" | "long" | "parseable" | "link" | "package-lock-only" | "unicode"
    ) {
        return Ok(false);
    }
    let enabled = super::config::boolean_operand(inline, iter)?;
    cli.insert(name.into(), (enabled == (name == key)).to_string());
    Ok(true)
}

fn parse_depth(value: &str) -> Result<f64, String> {
    modpkg_config::typed_field::number(value)
        .and_then(|number| number.as_f64())
        .ok_or_else(|| "EUSAGE: invalid depth".into())
}

// A project without a name still has an installation identity. It is not
// an enumerable manifest field in npm query or the short JSON listing.
pub(super) fn project_name(root: &Node, cwd: &std::path::Path) -> String {
    if root.name.is_empty() {
        modpkg_arborist::node::detached::folder_name(cwd).unwrap_or_default()
    } else {
        root.name.clone()
    }
}

pub(super) fn inspection_manifest(
    node: &Node,
    cwd: &std::path::Path,
    lock_only: bool,
) -> Result<Value, String> {
    // loadActual reads normalized manifests. loadVirtual uses the lock
    // record for registry nodes, then Node.syncNormalize in both cases.
    // This display pass must not scan bin directories or mutate the tree.
    let mut package = modpkg_package_json::PackageJson::create(cwd);
    package.content = node.package.clone();
    // loadVirtual.#loadNode supplies nameFromFolder before the synchronous
    // normalizer derives _id, even when the root manifest is empty.
    if lock_only && node.location.is_empty() && node.package_name().is_empty() {
        package.content["name"] = json!(project_name(node, cwd));
    }
    if !lock_only || node.location.is_empty() {
        package.normalize_steps(&["_attributes", "bin"], None)?;
    }
    package.sync_normalize()?;
    Ok(package.content)
}

fn details(
    output: &mut Value,
    node: &Node,
    cwd: &std::path::Path,
    lock_only: bool,
) -> Result<(), String> {
    let Value::Object(mut fields) = inspection_manifest(node, cwd, lock_only)? else {
        return Err("EINVALIDPACKAGEDATA: invalid package metadata".into());
    };
    let mut deps = match fields.shift_remove("dependencies") {
        Some(Value::Object(deps)) => deps,
        _ => serde_json::Map::new(),
    };
    if let Some(extra) = fields
        .get("optionalDependencies")
        .and_then(Value::as_object)
    {
        deps.extend(extra.clone());
    }
    // npm writes the install name before assigning packageInfo. The
    // manifest can replace its value without changing the key position.
    output["name"] = if node.location.is_empty() {
        json!(project_name(node, cwd))
    } else {
        json!(node.name)
    };
    for (key, value) in fields {
        output[key] = value;
    }
    output["extraneous"] = json!(false);
    output["path"] = json!(node_path(cwd, &node.location));
    output["_dependencies"] = Value::Object(deps);
    for field in ["devDependencies", "peerDependencies"] {
        if output[field].is_null() {
            output[field] = json!({});
        }
    }
    super::pkg::normalize_projection(output);
    Ok(())
}

pub fn ls(
    input: &[String],
    exit: &mut crate::utils::exit_handler::ExitHandler,
    force_long: bool,
) -> Result<i32, String> {
    let selection = super::workspaces::select_inspection(input)?;
    let args = &selection.args;
    let mut cli = BTreeMap::new();
    let mut global = false;
    let mut global_prefix = None;
    let mut strategy = None;
    let mut filters = Vec::new();
    let mut iter = args.iter().peekable();
    while let Some(arg) = iter.next() {
        if inspection_option(arg, &mut iter, &mut cli)
            || dependency_option(arg, &mut iter, &mut cli)?
            || listing_option(arg, &mut iter, &mut cli)?
        {
            continue;
        }
        match arg.as_str() {
            "--" => {
                filters.extend(iter.map(String::as_str));
                break;
            }
            "--global" | "-g" | "--location=global" => {
                global = true;
                cli.insert("global".into(), "true".into());
            }
            "--prefix" => global_prefix = Some(iter.next().ok_or("Missing prefix")?.as_str()),
            s if s.starts_with("--prefix=") => global_prefix = Some(&s[9..]),
            "--install-strategy" => {
                strategy = Some(
                    iter.next()
                        .ok_or("EUSAGE: missing install strategy")?
                        .as_str(),
                )
            }
            s if s.starts_with("--install-strategy=") => {
                strategy = s.split_once('=').map(|(_, value)| value)
            }
            s if s.starts_with('-') => return Err(format!("EUSAGE: unsupported ls option {s}")),
            s => filters.push(s),
        }
    }
    let mut cwd = selection
        .workspace_prefix
        .clone()
        .unwrap_or_else(|| selection.targets[0].1.clone());
    let config = modpkg_config::Config::load_with_cli(&cwd, &cli).map_err(|e| e.to_string())?;
    let json = config
        .get("json")
        .map_or(exit.json, |value| value == "true");
    exit.json = json;
    exit.silent = config.get("loglevel") == Some("silent");
    selection.warn_inspection_config(&config);
    let scope = selection.inspection_scope(input, &config)?;
    // ll.js sets long after config loading, including an explicit --no-long.
    let long = force_long || config.get("long") == Some("true");
    let all = config.get("all") == Some("true");
    let link_only = config.get("link") == Some("true");
    let parseable = config.get("parseable") == Some("true");
    let lock_only = config.get("package-lock-only") == Some("true");
    let depth = config
        .get("depth")
        .and_then(|value| parse_depth(value).ok())
        .unwrap_or(if all || !filters.is_empty() {
            f64::INFINITY
        } else {
            0.0
        });
    let display = Display {
        long,
        ascii: !config.unicode(),
        color: config.color_for_tty(std::io::stdout().is_terminal()),
    };
    let omit = ["dev", "optional", "peer", "prod"]
        .into_iter()
        .filter(|kind| config.dependency_omitted(kind))
        .collect::<HashSet<_>>();
    global |= config.get("global") == Some("true") || config.get("location") == Some("global");
    if global {
        cwd = super::prefix::inspection_prefix(&config, global_prefix)?;
        if !cfg!(windows) {
            cwd.push("lib");
        }
    }
    let global_tree = global || config.flat_global();
    let arb = Arborist::new(&cwd);
    let (mut tree, legacy) = if lock_only {
        metadata::virtual_tree(&arb)?
    } else if global_tree {
        let actual = super::prefix::inspection_tree(&arb).map_err(|e| e.to_string())?;
        (actual, false)
    } else {
        (arb.load_actual().map_err(|e| e.to_string())?, false)
    };
    let install_links = config.get("install-links") == Some("true");
    let linked = strategy.or_else(|| config.get("install-strategy")) == Some("linked");
    if !lock_only && !global_tree && linked {
        tree.synthesize_workspace_links()
            .map_err(|e| e.to_string())?;
    }
    let hidden = (!lock_only && !global_tree)
        .then(|| metadata::hidden(&cwd, &tree))
        .flatten();
    let missing = if !lock_only
        && !global_tree
        && tree
            .inventory
            .iter()
            .any(|(_, n)| !n.is_top() && n.errors.iter().any(|e| e.code == "ENOENT"))
    {
        metadata::missing_urls(&cwd)
    } else {
        Default::default()
    };
    let root = tree.root().ok_or("ENOENT: missing root")?;
    let broken = root.errors.iter().any(|e| e.code == "EJSONPARSE");
    let root_name = project_name(root, &cwd);
    let display_name = global || root.package.as_object().is_some_and(|pkg| !pkg.is_empty());
    let workspace_paths: HashSet<_> = root
        .edges_out
        .values()
        .filter(|e| e.kind == EdgeType::Workspace)
        .filter_map(|e| e.spec.strip_prefix("file:"))
        .collect();
    let flags = tree.calc_dep_flags(Flags::default());
    let mut extras = BTreeMap::<&str, Vec<&Node>>::new();
    for (loc, node) in tree.inventory.iter() {
        if !legacy && flags[loc].extraneous && !node.is_top() {
            let parent = loc.rsplit_once("/node_modules/").map_or("", |(p, _)| p);
            extras.entry(parent).or_default().push(node);
        }
    }
    let mut output = json!({});
    if let Some(version) = &root.version {
        output["version"] = json!(version);
    }
    // A global store reached through a symlink is an Arborist Link.
    // Its resolved spec is relative to the logical root's parent.
    if cfg!(unix)
        && global
        && json
        && !lock_only
        && let Ok(target) = cwd.canonicalize()
        && target != cwd
    {
        let resolved = link_resolved(&cwd.to_string_lossy(), &target.to_string_lossy());
        output["resolved"] = json!(resolved);
        if long {
            output["name"] = json!(root_name);
        }
    } else if display_name && !root_name.is_empty() {
        output["name"] = json!(root_name);
    }
    if long && json {
        details(&mut output, root, &cwd, lock_only)?;
    }
    let mut items = vec![Item {
        node: Some(root),
        depth: 0,
        name: root.name.clone(),
        label: id(root),
        invalid_at: None,
        description: root.package["description"].as_str().unwrap_or_default(),
        output,
        // initTree marks only unfiltered roots. Descendants can include
        // their ancestors later, but the project is never its own match.
        include: filters.is_empty(),
        children: Vec::new(),
    }];
    let mut seen = HashSet::from([""]);
    // Missing nodes share an undefined path in npm's seenNodes map.
    // Only the first keeps the original required spec when serialized.
    let mut seen_missing = false;
    let mut problems = Vec::new();
    let mut invalid_reasons = BTreeMap::<&str, String>::new();
    let mut cursor = 0;
    while cursor < items.len() {
        let parent_idx = cursor;
        cursor += 1;
        let Some(parent) = items[parent_idx].node else {
            continue;
        };
        let parent = parent
            .target
            .as_deref()
            .and_then(|t| tree.inventory.get(t))
            .unwrap_or(parent);
        let level = items[parent_idx].depth;
        if level as f64 > depth {
            continue;
        }
        if level > 256 {
            return Err("E2BIG: dependency tree too deep".into());
        }
        let mut children = BTreeMap::new();
        for edge in parent.edges_out.values() {
            if !scope.accepts(edge) || linked && level > 0 && edge.kind == EdgeType::Dev {
                continue;
            }
            let child = edge.to.as_deref().and_then(|loc| tree.inventory.get(loc));
            if level == 0
                && (parent.location.is_empty() && scope.selects_members() && child.is_none()
                    || edge.kind == EdgeType::Prod && omit.contains("prod")
                    || edge.kind == EdgeType::Dev && omit.contains("dev")
                    || edge.optional() && omit.contains("optional")
                    || edge.peer() && omit.contains("peer")
                    || link_only
                        && edge.kind != EdgeType::Workspace
                        && child.is_none_or(|c| c.target.is_none()))
            {
                continue;
            }
            children.insert(&edge.name, (child, Some(edge)));
        }
        if let Some(nodes) = extras.get(parent.location.as_str()) {
            for node in nodes {
                children.entry(&node.name).or_insert((Some(node), None));
            }
        }
        let mut children = children.into_iter().collect::<Vec<_>>();
        children.sort_by_cached_key(|(name, _)| package_order(name));
        for (name, (node, edge)) in children {
            let include =
                filters.is_empty() || node.is_some_and(|n| filters.iter().any(|f| n.satisfies(f)));
            let mut output = json!({});
            let mut issues = Vec::new();
            let mut deduped = false;
            let mut label = String::new();
            let mut invalid_at = None;
            if let Some(n) = node {
                deduped = !seen.insert(n.location.as_str());
                let meta = hidden
                    .as_ref()
                    .and_then(|lock| lock.packages.get(&n.location))
                    .unwrap_or(&Value::Null);
                let resolved = n.package["resolved"]
                    .as_str()
                    .or_else(|| n.package["_resolved"].as_str())
                    .or_else(|| meta["resolved"].as_str())
                    .or_else(|| {
                        n.errors
                            .iter()
                            .any(|e| e.code == "ENOENT")
                            .then(|| missing.get(&n.location).map(String::as_str))
                            .flatten()
                    });
                let git = resolved.filter(|s| s.starts_with("git+"));
                label = id(n);
                if !deduped
                    && n.target
                        .as_deref()
                        .is_some_and(|target| workspace_paths.contains(target))
                {
                    label = display.paint(94, &label);
                }
                if include && !filters.is_empty() {
                    label = display.paint(33, &label);
                }
                if let Some(version) = &n.version {
                    output["version"] = json!(version);
                }
                if deduped {
                    label.push_str(&format!(" {}", display.paint(2, "deduped")));
                } else {
                    if let Some(target) = &n.target {
                        output["resolved"] = json!(link_resolved(&n.location, target));
                    } else if let Some(url) = resolved {
                        output["resolved"] = json!(url);
                    }
                    output["overridden"] = json!(tree.overridden(n));
                }
                if long && json {
                    details(&mut output, n, &cwd, lock_only)?;
                }
                let path = node_path(&cwd, &n.location);
                if let Some(e) = edge
                    && !tree.edge_valid_with_install_links(e, install_links)
                    && !git.is_some_and(|url| metadata::matches_git(e, n, url))
                {
                    let from = if e.from.is_empty() {
                        "the root project"
                    } else {
                        &e.from
                    };
                    let reasons = invalid_reasons.entry(n.location.as_str()).or_default();
                    if !reasons.is_empty() {
                        reasons.push_str(", ");
                    }
                    reasons.push_str(&format!("{} from {from}", json!(e.spec)));
                }
                if let Some(invalid) = invalid_reasons.get(n.location.as_str()) {
                    invalid_at = Some(label.len());
                    output["invalid"] = json!(invalid);
                    issues.push(format!("invalid: {} {}", id(n), path.display()));
                }
                if !global && flags[n.location.as_str()].extraneous && !deduped && !n.is_top() {
                    label.push_str(&format!(" {}", display.paint(31, "extraneous")));
                    output["extraneous"] = json!(true);
                    issues.push(format!("extraneous: {} {}", id(n), path.display()));
                }
                if output["overridden"] == true {
                    label.push_str(&format!(" {}", display.paint(2, "overridden")));
                }
                if !deduped {
                    let provenance = if lock_only { &n.package } else { meta };
                    if let Some(patch) = provenance["patched"]["path"].as_str() {
                        output["patched"] = json!(patch);
                        label.push_str(&format!(
                            " {}",
                            display.paint(36, &format!("[patched: {patch}]"))
                        ));
                    }
                    for (key, source) in [
                        ("packageExtensionsApplied", "packageExtensions"),
                        ("npmExtensionApplied", ".npm-extension"),
                    ] {
                        if let Some(value) = provenance.get(key) {
                            output[key] = value.clone();
                            let applied = display::extension(value);
                            if !applied.is_empty() {
                                label.push_str(&format!(
                                    " {}",
                                    display.paint(2, &format!("{source}: {applied}"))
                                ));
                            }
                        }
                    }
                    if let Some(url) = git {
                        label.push_str(&format!(" ({url})"));
                    }
                }
                if let Some(target) = &n.target {
                    // Like npm's relativePrefix + path.relative, links use
                    // native separators in human output only.
                    let relative = node_path(std::path::Path::new("."), target);
                    label.push_str(&format!(" -> {}", relative.display()));
                }
            } else if let Some(e) = edge {
                let first_missing = !std::mem::replace(&mut seen_missing, true);
                let optional = if e.optional() { "OPTIONAL " } else { "" };
                let message = display.paint(
                    if e.optional() { 33 } else { 31 },
                    &format!("UNMET {optional}DEPENDENCY"),
                );
                label = format!("{message} {}@{}", name, e.spec);
                if !e.optional() {
                    let required = if e.kind == EdgeType::Workspace {
                        format!(
                            "file:{}",
                            cwd.join(e.spec.trim_start_matches("file:")).display()
                        )
                    } else {
                        e.spec.clone()
                    };
                    if first_missing {
                        // mapEdgesToNodes keeps the unmodified pkgid in
                        // diagnostics, but defaults an empty request to '*'.
                        output["required"] = json!(if required.is_empty() {
                            "*"
                        } else {
                            required.as_str()
                        });
                    }
                    output["missing"] = json!(true);
                    issues.push(format!(
                        "missing: {}@{}, required by {}",
                        name,
                        required,
                        id(parent)
                    ));
                }
            }
            if include && !issues.is_empty() {
                output["problems"] = json!(issues);
                for issue in issues {
                    if !problems.contains(&issue) {
                        problems.push(issue);
                    }
                }
            }
            let child_idx = items.len();
            items[parent_idx].children.push(child_idx);
            items.push(Item {
                node: node.filter(|_| !deduped),
                depth: if node
                    .and_then(|n| n.target.as_deref())
                    .is_some_and(|target| workspace_paths.contains(target))
                {
                    0
                } else {
                    level + 1
                },
                name: name.clone(),
                label,
                invalid_at,
                description: node
                    .and_then(|n| n.package["description"].as_str())
                    .unwrap_or_default(),
                output,
                include,
                children: vec![],
            });
        }
    }
    // npm holds the original node by reference. A duplicate keeps the
    // reasons known at the moment it is encountered, while the first
    // occurrence includes subsequent invalid incoming edges as well.
    for item in &mut items {
        if let Some(pos) = item.invalid_at {
            if let Some(node) = item.node
                && let Some(invalid) = invalid_reasons.get(node.location.as_str())
            {
                item.output["invalid"] = json!(invalid);
            }
            if let Some(invalid) = item.output["invalid"].as_str() {
                item.label.insert_str(
                    pos,
                    &format!(" {}", display.paint(31, &format!("invalid: {invalid}"))),
                );
            }
        }
    }
    if broken && json {
        problems.push(format!(
            "error in {}: Failed to parse root package.json",
            cwd.display()
        ));
    }
    if !problems.is_empty() {
        items[0].output["problems"] = json!(problems);
    }
    if broken && json {
        items[0].output["invalid"] = json!(true);
    }
    let matched = items.iter().any(|item| item.include);
    for i in (0..items.len()).rev() {
        for j in items[i].children.clone() {
            if items[j].include {
                if !parseable || json {
                    items[i].include = true;
                }
                if json {
                    let name = items[j].name.clone();
                    let child = items[j].output.take();
                    items[i].output["dependencies"][name] = child;
                }
            }
        }
        if json
            && let Some(deps) = items[i]
                .output
                .get_mut("dependencies")
                .and_then(Value::as_object_mut)
        {
            super::pkg::order_properties(deps);
        }
    }
    let failed = problems.iter().any(|p| !p.starts_with("extraneous:"));
    if json {
        if broken {
            items[0].output = crate::utils::exit_handler::merge_error(
                [items[0].output.take()],
                Some("EJSONPARSE"),
                "Failed to parse root package.json",
                "Failed to parse JSON data.\nNote: package.json must be actual JSON, not just JavaScript.",
            );
        } else if failed {
            items[0].output = crate::utils::exit_handler::merge_error(
                [items[0].output.take()],
                Some("ELSPROBLEMS"),
                &problems.join("\n"),
                "",
            );
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&items[0].output).map_err(|e| e.to_string())?
        );
        exit.written = true;
    } else if parseable {
        let mut printed = false;
        for item in items.iter().filter(|i| i.include) {
            let Some(n) = item.node else {
                continue;
            };
            let mut line = node_path(&cwd, &n.location).display().to_string();
            if long {
                if n.location.is_empty() {
                    line.push_str(&format!(
                        ":{root_name}@{}",
                        n.version.as_deref().unwrap_or_default()
                    ));
                } else {
                    line.push_str(&format!(":{}", id(n)));
                }
                if let Some(target) = &n.target {
                    line.push_str(&format!(":{}", node_path(&cwd, target).display()));
                }
                if item.output["extraneous"] == true {
                    line.push_str(":EXTRANEOUS");
                }
                if !item.output["invalid"].is_null() {
                    line.push_str(":INVALID");
                }
                if item.output["overridden"] == true {
                    line.push_str(":OVERRIDDEN");
                }
            }
            println!("{line}");
            printed = true;
        }
        if !printed {
            // output.standard('') terminates even an empty path listing.
            println!();
        }
    } else {
        let bar = if display.ascii { "|" } else { "│" };
        if !display_name || root_name.is_empty() || global {
            display.line(&cwd.display().to_string());
        } else {
            let id = format!(
                "{}@{}",
                root_name,
                root.version.as_deref().unwrap_or_default()
            );
            if long {
                display.line(&id);
                display.line(&format!("{bar} {}", cwd.display()));
            } else {
                display.line(&format!("{id} {}", cwd.display()));
            }
        }
        // ls appends the description even to a path-only root. Archy
        // prefixes every line, including an empty description.
        if long {
            for line in items[0].description.split('\n') {
                display.line(&format!("{bar} {line}"));
            }
        }
        display.human(&items, 0, "");
        display.line("");
    }
    if broken {
        return Err("EJSONPARSE: Failed to parse root package.json".into());
    }
    if failed {
        return Err(format!("ELSPROBLEMS: {}", problems.join("\n")));
    }
    // ls.js sets process.exitCode for a filtered-out root without
    // throwing. Its parseable visitor returns null, so it never sets it.
    Ok(i32::from(!matched && (json || !parseable)))
}
