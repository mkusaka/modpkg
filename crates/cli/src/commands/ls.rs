//! Breadth-first listing from npm/cli lib/commands/ls.js.
use modpkg_arborist::{Arborist, EdgeType, Flags, Node};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

fn id(node: &Node) -> String {
    let name = if node.package_name() != node.name {
        format!("{}@npm:{}", node.name, node.package_name())
    } else {
        node.name.clone()
    };
    node.version
        .as_ref()
        .map_or_else(|| name.clone(), |v| format!("{name}@{v}"))
}

// npm sorts by pkgid using the English collator *before* claiming the
// first occurrence of a shared dependency. The separator is significant:
// "remark-gfm@1" precedes "remark@1", while "remarks@1" follows both.
// Registry names use ASCII. Fold case at the primary level and compare
// lowercase before uppercase when the primary keys are equal.
fn package_order(name: &str) -> (Vec<u8>, Vec<bool>) {
    let punctuation = br##" _-,;:!?.'"()[]{}@*/\&#%`^+<=>|~$"##;
    let primary = name
        .bytes()
        .chain(std::iter::once(b'@'))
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
    output: Value,
    include: bool,
    children: Vec<usize>,
}

fn human(items: &[Item<'_>], index: usize, prefix: &str) {
    let kids: Vec<_> = items[index]
        .children
        .iter()
        .copied()
        .filter(|&i| items[i].include)
        .collect();
    if index == 0 && kids.is_empty() {
        println!("└── (empty)");
    }
    for (i, &child) in kids.iter().enumerate() {
        let last = i + 1 == kids.len();
        let item = &items[child];
        let branch = if last { "└" } else { "├" };
        let joint = if item.children.iter().any(|&i| items[i].include) {
            "┬"
        } else {
            "─"
        };
        println!("{prefix}{branch}─{joint} {}", item.label);
        human(
            items,
            child,
            &format!("{prefix}{} ", if last { " " } else { "│" }),
        );
    }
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

fn parse_depth(value: &str) -> Result<usize, String> {
    value.parse().map_err(|_| "EUSAGE: invalid depth".into())
}

fn details(output: &mut Value, node: &Node, cwd: &std::path::Path) {
    for (key, value) in node.package.as_object().into_iter().flatten() {
        if key != "dependencies" {
            output[key] = value.clone();
        }
    }
    output["_id"] = json!(id(node));
    output["extraneous"] = json!(false);
    output["path"] = json!(if node.location.is_empty() {
        cwd.to_path_buf()
    } else {
        cwd.join(&node.location)
    });
    let mut deps = json!({});
    for field in ["dependencies", "optionalDependencies"] {
        if let Some(map) = node.package[field].as_object() {
            deps.as_object_mut().unwrap().extend(map.clone());
        }
    }
    output["_dependencies"] = deps;
    for field in ["peerDependencies", "devDependencies"] {
        if output[field].is_null() {
            output[field] = json!({});
        }
    }
}

pub fn ls(args: &[String], json: bool, mut long: bool) -> Result<(), String> {
    let selection = super::workspaces::select_implicit(args)?;
    let scope = selection.scope(args);
    let args = &selection.args;
    let mut omit = HashSet::new();
    let mut include_types = HashSet::new();
    let mut link_only = false;
    let mut parseable = false;
    let mut all = false;
    let mut lock_only = false;
    let mut strategy = None;
    let mut depth = None;
    let mut filters = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--long" | "-l" => long = true,
            "--parseable" | "-p" => parseable = true,
            "--all" | "-a" => all = true,
            "--link" => link_only = true,
            "--production" => {
                omit.insert("dev");
            }
            "--omit" | "--include" => {
                let value = iter
                    .next()
                    .ok_or("EUSAGE: expected dependency type")?
                    .as_str();
                if arg == "--omit" {
                    omit.insert(value);
                } else {
                    include_types.insert(value);
                }
            }
            s if s.starts_with("--omit=") => {
                omit.insert(&s[7..]);
            }
            s if s.starts_with("--include=") => {
                include_types.insert(&s[10..]);
            }
            "--package-lock-only" => lock_only = true,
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
            "--depth" => depth = Some(parse_depth(iter.next().ok_or("EUSAGE: missing depth")?)?),
            s if s.starts_with("--depth=") => depth = Some(parse_depth(&s[8..])?),
            s if s.starts_with('-') => return Err(format!("EUSAGE: unsupported ls option {s}")),
            s => filters.push(s),
        }
    }
    let depth = depth.unwrap_or(if all || !filters.is_empty() {
        usize::MAX
    } else {
        0
    });
    omit.retain(|key| !include_types.contains(key));
    if omit
        .iter()
        .any(|key| !matches!(*key, "dev" | "peer" | "optional"))
    {
        return Err("EUSAGE: unsupported omit value".into());
    }
    let cwd = selection
        .workspace_prefix
        .clone()
        .unwrap_or_else(|| selection.targets[0].1.clone());
    let arb = Arborist::new(&cwd);
    let mut tree = if lock_only {
        arb.load_virtual()
    } else {
        arb.load_actual()
    }
    .map_err(|e| e.to_string())?;
    if !lock_only {
        let config = modpkg_config::Config::load(&cwd).map_err(|e| e.to_string())?;
        if strategy.or_else(|| config.get("install-strategy")) == Some("linked") {
            tree.synthesize_workspace_links()
                .map_err(|e| e.to_string())?;
        }
    }
    let root = tree.root().ok_or("ENOENT: missing root")?;
    if root.errors.iter().any(|e| e.code == "EJSONPARSE") {
        return Err("EJSONPARSE: Failed to parse root package.json".into());
    }
    let workspace_paths: HashSet<_> = root
        .edges_out
        .values()
        .filter(|e| e.kind == EdgeType::Workspace)
        .filter_map(|e| e.spec.strip_prefix("file:"))
        .collect();
    let flags = tree.calc_dep_flags(Flags::default());
    let mut extras = BTreeMap::<&str, Vec<&Node>>::new();
    for (loc, node) in tree.inventory.iter() {
        if flags[loc].extraneous && !node.is_top() {
            let parent = loc.rsplit_once("/node_modules/").map_or("", |(p, _)| p);
            extras.entry(parent).or_default().push(node);
        }
    }
    let mut output = json!({});
    if let Some(version) = &root.version {
        output["version"] = json!(version);
    }
    if !root.name.is_empty() {
        output["name"] = json!(root.name);
    }
    if long && json {
        details(&mut output, root, &cwd);
    }
    let mut items = vec![Item {
        node: Some(root),
        depth: 0,
        name: root.name.clone(),
        label: id(root),
        output,
        include: filters.is_empty(),
        children: Vec::new(),
    }];
    let mut seen = HashSet::from([""]);
    // Missing nodes share an undefined path in npm's seenNodes map.
    // Only the first keeps the original required spec when serialized.
    let mut seen_missing = false;
    let mut problems = Vec::new();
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
        if level > depth {
            continue;
        }
        if level > 256 {
            return Err("E2BIG: dependency tree too deep".into());
        }
        let mut children = BTreeMap::new();
        for edge in parent.edges_out.values() {
            if !scope.accepts(edge) {
                continue;
            }
            let child = edge.to.as_deref().and_then(|loc| tree.inventory.get(loc));
            if level == 0
                && (parent.location.is_empty()
                    && selection.workspace_prefix.is_some()
                    && child.is_none()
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
            let include = filters.is_empty()
                || node.is_some_and(|n| filters.iter().any(|f| super::explain::matches_spec(n, f)));
            let mut output = json!({});
            let mut issue = None;
            let mut deduped = false;
            let mut label = String::new();
            if let Some(n) = node {
                deduped = !seen.insert(n.location.as_str());
                label = id(n);
                if let Some(version) = &n.version {
                    output["version"] = json!(version);
                }
                if deduped {
                    label.push_str(" deduped");
                } else {
                    if let Some(target) = &n.target {
                        output["resolved"] = json!(link_resolved(&n.location, target));
                    } else if let Some(url) = n.package["resolved"]
                        .as_str()
                        .or_else(|| n.package["_resolved"].as_str())
                    {
                        output["resolved"] = json!(url);
                    }
                    output["overridden"] = json!(
                        edge.is_some_and(|e| e.override_key.is_some() && e.spec != e.raw_spec)
                    );
                }
                if long && json {
                    details(&mut output, n, &cwd);
                }
                let path = cwd.join(&n.location);
                if let Some(e) = edge
                    && !tree.edge_valid(e)
                {
                    let from = if e.from.is_empty() {
                        "the root project"
                    } else {
                        &e.from
                    };
                    let invalid = format!("{} from {from}", json!(e.spec));
                    label.push_str(&format!(" invalid: {invalid}"));
                    output["invalid"] = json!(invalid);
                    issue = Some(format!("invalid: {} {}", id(n), path.display()));
                } else if flags[n.location.as_str()].extraneous && !deduped && !n.is_top() {
                    label.push_str(" extraneous");
                    output["extraneous"] = json!(true);
                    issue = Some(format!("extraneous: {} {}", id(n), path.display()));
                }
                if let Some(target) = &n.target {
                    label.push_str(&format!(" -> ./{target}"));
                }
            } else if let Some(e) = edge {
                let first_missing = !std::mem::replace(&mut seen_missing, true);
                let optional = if e.optional() { "OPTIONAL " } else { "" };
                label = format!("UNMET {optional}DEPENDENCY {}@{}", name, e.spec);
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
                        output["required"] = json!(required);
                    }
                    output["missing"] = json!(true);
                    issue = Some(format!(
                        "missing: {}@{}, required by {}",
                        name,
                        required,
                        id(parent)
                    ));
                }
            }
            if include && let Some(issue) = issue {
                output["problems"] = json!([issue]);
                if !problems.contains(&issue) {
                    problems.push(issue);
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
                output,
                include,
                children: vec![],
            });
        }
    }
    if !problems.is_empty() {
        items[0].output["problems"] = json!(problems);
    }
    for i in (0..items.len()).rev() {
        for j in items[i].children.clone() {
            if items[j].include {
                items[i].include = true;
                if json {
                    let name = items[j].name.clone();
                    let child = items[j].output.take();
                    items[i].output["dependencies"][name] = child;
                }
            }
        }
    }
    let failed = problems.iter().any(|p| !p.starts_with("extraneous:"));
    if json {
        if failed {
            items[0].output["error"] =
                json!({"code":"ELSPROBLEMS","summary":problems.join("\n"),"detail":""});
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&items[0].output).map_err(|e| e.to_string())?
        );
    } else if parseable {
        for item in items.iter().filter(|i| i.include) {
            let Some(n) = item.node else {
                continue;
            };
            let mut line = if n.location.is_empty() {
                cwd.display().to_string()
            } else {
                cwd.join(&n.location).display().to_string()
            };
            if long {
                line.push_str(&format!(":{}", id(n)));
                if let Some(target) = &n.target {
                    line.push_str(&format!(":{}", cwd.join(target).display()));
                }
                if item.output["extraneous"] == true {
                    line.push_str(":EXTRANEOUS");
                }
                if !item.output["invalid"].is_null() {
                    line.push_str(":INVALID");
                }
            }
            println!("{line}");
        }
    } else {
        if root.name.is_empty() {
            println!("{}", cwd.display());
        } else if long {
            println!("{}\n│ {}", id(root), cwd.display());
        } else {
            println!("{} {}", id(root), cwd.display());
        }
        human(&items, 0, "");
        println!();
    }
    if failed {
        return Err(format!("ELSPROBLEMS: {}", problems.join("\n")));
    }
    if !items[0].include {
        return Err("No matching dependencies".into());
    }
    Ok(())
}
