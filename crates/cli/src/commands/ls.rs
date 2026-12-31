//! Breadth-first listing from npm/cli lib/commands/ls.js.
use modpkg_arborist::{Arborist, EdgeType, Flags, Node};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::IsTerminal;

mod display;
mod metadata;
use super::prefix::node_path;
use display::{Display, id};

struct Item<'a> {
    node: Option<&'a Node>,
    depth: usize,
    name: String,
    label: String,
    invalid_at: Option<(usize, usize)>,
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
// nopt drops invalid entries, but even an empty list supplied by the CLI
// replaces its inherited value. Report after loading the effective loglevel.
#[derive(Default)]
pub(super) struct InspectionOptions {
    invalid: Vec<(String, String)>,
}

impl InspectionOptions {
    // Query can fetch registry data, so retain its validated registry binding.
    // Local listings still consume the URL and report invalid option values.
    pub(super) fn transport(
        &mut self,
        arg: &str,
        iter: &mut std::iter::Peekable<std::slice::Iter<'_, String>>,
        cli: &mut BTreeMap<String, String>,
        local_only: bool,
    ) -> bool {
        let Some(raw) = arg.strip_prefix("--") else {
            return false;
        };
        let (flag, inline) = raw
            .split_once('=')
            .map_or((raw, None), |(k, v)| (k, Some(v)));
        let (key, negated) = modpkg_cli::npx::npm_negation(flag);
        let numeric = crate::utils::cmd_list::registry_fetch_key(key);
        if !(numeric || key == "cache" || local_only && key == "registry") {
            return false;
        }
        if key != flag && inline.is_some() {
            return false;
        }
        self.invalid.retain(|(name, _)| name != key);
        cli.remove(key);
        let operand = inline.or_else(|| {
            iter.next_if(|v| {
                v.as_str() != "--" && (flag == key || matches!(v.as_str(), "true" | "false"))
            })
            .map(String::as_str)
        });
        if flag != key || operand.is_none() {
            let enabled = (operand != Some("false")) != negated;
            if numeric {
                cli.insert(key.into(), u8::from(enabled).to_string());
            } else {
                self.invalid.push((key.into(), enabled.to_string()));
            }
            return true;
        }
        let value = operand.unwrap_or_default().trim();
        if super::config::invalid_requirement(key, value).is_some() {
            self.invalid
                .push((key.into(), super::config::invalid_display(key, value)));
        } else {
            cli.insert(key.into(), value.into());
        }
        true
    }

    pub(super) fn dependency<'a>(
        &mut self,
        arg: &'a str,
        iter: &mut std::iter::Peekable<std::slice::Iter<'a, String>>,
        cli: &mut BTreeMap<String, String>,
        positional: impl FnOnce(&'a str),
    ) -> Result<bool, String> {
        let Some(raw) = arg.strip_prefix("--") else {
            return Ok(false);
        };
        let (flag, inline) = raw
            .split_once('=')
            .map_or((raw, None), |(k, v)| (k, Some(v)));
        let (key, negated) = modpkg_cli::npx::npm_negation(flag);
        if let ("global", Some(value)) = (flag, inline) {
            cli.insert(flag.into(), value.into());
            return Ok(true);
        }
        let next = inline.or_else(|| {
            iter.peek()
                .copied()
                .map(String::as_str)
                .filter(|s| *s != "--")
        });
        if matches!(key, "depth" | "expect-result-count") {
            self.invalid.retain(|(name, _)| name != key);
            cli.remove(key);
            let value = if flag == key {
                if inline.is_none() && next.is_some() {
                    iter.next();
                }
                match next.map(str::trim) {
                    None => "1",
                    Some("false") => "null",
                    Some(value) => value,
                }
            } else {
                let operand = next.filter(|v| {
                    matches!(*v, "null" | "true" | "false")
                        || !v.is_empty() && inspection_number(v).is_some()
                });
                if inline.is_none() && operand.is_some() {
                    iter.next();
                } else if operand.is_none()
                    && let Some(extra) = inline
                {
                    positional(extra);
                }
                match operand {
                    Some(value) if !matches!(value, "true" | "false") => value,
                    _ if (operand != Some("false")) != negated => "1",
                    _ => "null",
                }
            };
            if value != "null" && inspection_number(value).is_none() {
                self.invalid
                    .push((key.into(), super::config::invalid_display(key, value)));
                return Ok(true);
            }
            if let Some(other) = modpkg_config::Config::conflicting_cli_option(key, cli) {
                return Err(format!(
                    "Exit prior to config file resolving\ncause\n--{key} cannot be provided when using --{other}"
                ));
            }
            cli.insert(key.into(), value.into());
            return Ok(true);
        }
        let list = matches!(key, "include" | "omit");
        let nullable_scalar = matches!(key, "only" | "also" | "audit-level");
        let scalar = nullable_scalar || matches!(key, "install-strategy" | "location");
        if !list && !scalar && !matches!(key, "production" | "optional" | "dev" | "install-links") {
            return Ok(false);
        }
        if !list && !scalar {
            let nullable = matches!(key, "production" | "optional");
            let value = next.filter(|v| matches!(*v, "true" | "false") || nullable && *v == "null");
            if value.is_some() && inline.is_none() {
                iter.next();
            } else if value.is_none()
                && let Some(extra) = inline
            {
                // nopt leaves an unrecognized boolean operand positional.
                positional(extra);
            }
            let value = if value == Some("null") {
                "null".into()
            } else {
                ((value != Some("false")) != negated).to_string()
            };
            cli.insert(key.into(), value);
            return Ok(true);
        }
        if list {
            cli.entry(key.into()).or_default();
        } else {
            // nopt validates only the last occurrence of each scalar.
            cli.remove(key);
            self.invalid.retain(|(name, _)| name != key);
        }
        let literal = next
            .map(str::trim)
            .filter(|v| super::config::invalid_requirement(key, v).is_none());
        let boolean = next.filter(|v| matches!(*v, "true" | "false"));
        if inline.is_none()
            && (key == flag || literal.is_some() || boolean.is_some())
            && next.is_some()
        {
            iter.next();
        }
        if let Some(kind) = literal {
            if list {
                super::script_env::push_kind(cli, key, kind);
            } else {
                cli.insert(key.into(), kind.into());
            }
            return Ok(true);
        }
        let display = if key != flag {
            if boolean.is_none()
                && let Some(extra) = inline
            {
                positional(extra);
            }
            let enabled = (boolean != Some("false")) != negated;
            if nullable_scalar && !enabled {
                cli.insert(key.into(), "null".into());
                return Ok(true);
            }
            enabled.to_string()
        } else {
            if nullable_scalar && next == Some("false") {
                cli.insert(key.into(), "null".into());
                return Ok(true);
            }
            next.map_or_else(
                || "true".into(),
                |value| super::config::invalid_display(key, value.trim()),
            )
        };
        self.invalid.push((key.to_owned(), display));
        Ok(true)
    }

    pub(super) fn report(
        self,
        config: &modpkg_config::Config,
        args: &[String],
    ) -> Result<(), String> {
        super::config::validate_dependency_lists(config)?;
        if matches!(config.get("loglevel"), Some("silent" | "error")) {
            return Ok(());
        }
        self.report_invalid();
        super::script_env::report_legacy(config, args);
        super::config::report_dependency_sources(config);
        crate::base_cmd::warn_force(config);
        Ok(())
    }

    pub(super) fn report_invalid(self) {
        for (key, value) in self.invalid {
            let requirement = if modpkg_config::typed_field::nullable_number(&key) {
                "one of: null, numeric value".into()
            } else if key == "cache" {
                "valid filesystem path".into()
            } else if key == "registry" {
                "full url with \"http://\"".into()
            } else if modpkg_config::typed_field::npm_number(&key) {
                "numeric value".into()
            } else if let Some(choices) = modpkg_config::typed_field::npm_choices(&key) {
                format!("one of: {}", choices.join(", "))
            } else {
                super::config::dependency_requirement(&key).to_owned()
            };
            eprintln!("mod warn invalid config {key}={value} set in command line options");
            eprintln!("mod warn invalid config Must be {requirement}");
        }
    }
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
        _ => return false,
    };
    cli.insert(field.into(), value.into());
    true
}

pub(crate) fn listing_boolean(flag: &str) -> Option<(&str, bool)> {
    if let Some(save) = crate::utils::cmd_list::inspection_save(flag) {
        return Some(save);
    }
    let key = match flag {
        "-l" => "long",
        "-p" => "parseable",
        "-a" => "all",
        "-f" => "force",
        "-y" => "yes",
        "-n" | "--no" => return Some(("yes", true)),
        _ => flag.strip_prefix("--")?,
    };
    let (name, negated) = modpkg_cli::npx::npm_negation(key);
    matches!(
        name,
        "all"
            | "json"
            | "color"
            | "expect-results"
            | "long"
            | "parseable"
            | "link"
            | "package-lock-only"
            | "unicode"
            | "package-lock"
            | "legacy-peer-deps"
            | "strict-peer-deps"
            | "force"
            | "yes"
            | "foreground-scripts"
            | "bin-links"
            | "progress"
            | "prefer-dedupe"
            | "omit-lockfile-registry-resolved"
            | "rebuild-bundle"
            | "offline"
            | "prefer-online"
            | "prefer-offline"
            | "engine-strict"
            | "strict-allow-scripts"
            | "update-notifier"
            | "ignore-scripts"
            | "fund"
            | "audit"
    )
    .then_some((name, negated))
}

// npm parses these options for every inspection command. Only ls uses
// display and depth, query can also select the virtual tree, and explain
// always reads the installed tree, even with --package-lock-only.
pub(super) fn listing_option<'a>(
    arg: &'a str,
    iter: &mut std::iter::Peekable<std::slice::Iter<'a, String>>,
    cli: &mut BTreeMap<String, String>,
    positional: impl FnOnce(&'a str),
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
    let (flag, inline) = arg
        .split_once('=')
        .map_or((arg, None), |(k, v)| (k, Some(v)));
    let Some((name, negated)) = listing_boolean(flag) else {
        return Ok(false);
    };
    let value = inline.or_else(|| {
        iter.next_if(|arg| {
            matches!(arg.as_str(), "true" | "false") || name == "color" && arg.as_str() == "always"
        })
        .map(String::as_str)
    });
    if let Some(other) = modpkg_config::Config::conflicting_cli_option(name, cli) {
        return Err(format!(
            "Exit prior to config file resolving\ncause\n--{name} cannot be provided when using --{other}"
        ));
    }
    if name == "color" && value == Some("always") {
        cli.insert(name.into(), "always".into());
    } else {
        // nopt separates an inline non-boolean as an ordinary operand.
        if let Some(extra) = value.filter(|v| !matches!(*v, "true" | "false" | "")) {
            positional(extra);
        }
        cli.insert(
            name.into(),
            ((value != Some("false")) != negated).to_string(),
        );
    }
    Ok(true)
}

pub(super) fn inspection_number(value: &str) -> Option<f64> {
    match super::config::infinite_number(value) {
        Some("-Infinity") => Some(f64::NEG_INFINITY),
        Some(_) => Some(f64::INFINITY),
        None => modpkg_config::typed_field::number(value)?.as_f64(),
    }
}

// Node.satisfies builds a request relative to the tree root. For
// directories, dep-valid compares lexical paths, not the raw request
// spelling or the realpath of the operand supplied by the user.
fn matches_operand(
    node: &Node,
    spec: &modpkg_npm_package_arg::PackageSpec,
    cwd: &std::path::Path,
) -> bool {
    if spec.kind == modpkg_npm_package_arg::Kind::File && node.package["resolved"].is_string() {
        return node.inspection_tarball(cwd, spec);
    }
    if spec.kind != modpkg_npm_package_arg::Kind::Directory {
        return node.satisfies_spec(spec);
    }
    let (Some(target), Some(requested)) = (&node.target, &spec.fetch_spec) else {
        return false;
    };
    spec.name.as_ref().is_none_or(|name| name == &node.name)
        && modpkg_npm_package_arg::node_relative(
            &node_path(cwd, target),
            std::path::Path::new(requested),
        )
        .is_ok_and(|path| path.as_os_str().is_empty())
}

fn details(
    output: &mut Value,
    node: &Node,
    cwd: &std::path::Path,
    lock_only: bool,
    display_lock: Option<(&modpkg_arborist::Shrinkwrap, &modpkg_config::Config)>,
    manifest_integrity: Option<&Option<Value>>,
) -> Result<(), String> {
    let Value::Object(mut fields) =
        metadata::listing_manifest(node, cwd, lock_only, display_lock, manifest_integrity)?
    else {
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
        json!(node.project_name(cwd))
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
        // npm's long projection uses package[field] || {}. Keep truthy
        // values (including arrays) and leave the source manifest alone.
        let value = &output[field];
        if value.is_null() || value == false || value.as_f64() == Some(0.0) || value == "" {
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
    let mut options = InspectionOptions::default();
    let mut global = false;
    let mut global_prefix = None;
    let mut filters = Vec::new();
    let mut iter = args.iter().peekable();
    while let Some(arg) = iter.next() {
        if inspection_option(arg, &mut iter, &mut cli)
            || options.transport(arg, &mut iter, &mut cli, true)
            || options.dependency(arg, &mut iter, &mut cli, |arg| filters.push(arg))?
            || listing_option(arg, &mut iter, &mut cli, |arg| filters.push(arg))?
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
            s if s != "-" && s.starts_with('-') => {
                return Err(format!("EUSAGE: unsupported ls option {s}"));
            }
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
    exit.listing = Some((
        if force_long { "ll" } else { "ls" },
        config.color_for_tty(std::io::stderr().is_terminal()),
    ));
    selection.warn_ignored_config(&config);
    options.report(&config, input)?;
    let scope = selection.inspection_scope(input, &config)?;
    let workspaces_disabled = scope.filtered() && !scope.selects_members();
    // ll.js sets long after config loading, including an explicit --no-long.
    let long = force_long || config.get("long") == Some("true");
    let all = config.get("all") == Some("true");
    let link_only = config.get("link") == Some("true");
    let parseable = config.get("parseable") == Some("true");
    let lock_only = config.get("package-lock-only") == Some("true");
    let depth =
        config
            .get("depth")
            .and_then(inspection_number)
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
    // npm can inherit prod from a config layer even though nopt drops
    // that value from the CLI array.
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
    // ls.js explicitly forces legacyPeerDeps=false, even when query
    // and explain honor the supplied or inherited preference.
    let arb = Arborist::new(&cwd);
    let mut headerless = false;
    let mut missing_public_lock = false;
    let mut manifest_integrities = HashMap::new();
    let (mut tree, legacy) = if lock_only {
        metadata::virtual_tree(&arb)?
    } else if global_tree {
        let actual = super::prefix::inspection_tree(&arb).map_err(|e| e.to_string())?;
        (actual, false)
    } else {
        let (actual, rejection, missing) =
            if long && json && config.get("install-strategy") != Some("linked") {
                arb.inspect_actual_listing(&mut manifest_integrities)
            } else {
                arb.inspect_actual(false)
            }
            .map_err(|e| e.to_string())?;
        missing_public_lock = missing;
        headerless = rejection.is_some_and(|e| e.code == "EINVALIDLOCK");
        (actual, false)
    };
    let install_links = config.get("install-links") == Some("true");
    let linked = config.get("install-strategy") == Some("linked");
    if !lock_only && !global_tree && linked {
        tree.synthesize_workspace_links()
            .map_err(|e| e.to_string())?;
    }
    // Patch metadata belongs to the validated lock, not the manifest.
    let fallback = headerless
        .then(|| metadata::legacy_hidden(&cwd, &tree))
        .flatten();
    let hidden = if lock_only || global_tree {
        None
    } else {
        tree.loaded_lock_snapshot().or(fallback.as_ref())
    };
    // A valid v3 hidden cache is a display source for ordinary installed
    // packages, not a replacement for the independently scanned graph.
    let display_lock = if long && json && !lock_only && !global_tree && !linked {
        tree.loaded_lock_snapshot()
            .filter(|lock| lock.version == 3)
            .map(|lock| (lock, &config))
    } else {
        None
    };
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
    let root_name = root.project_name(&cwd);
    let display_name = global || root.package.as_object().is_some_and(|pkg| !pkg.is_empty());
    let workspace_paths: HashSet<_> = root
        .edges_out
        .values()
        .filter(|e| e.kind == EdgeType::Workspace)
        .filter_map(|e| e.spec.strip_prefix("file:"))
        .collect();
    let flags = if lock_only {
        tree.virtual_flags().map_err(|e| e.to_string())?
    } else {
        tree.calc_dep_flags(Flags::default())
    };
    // Preserve Array.some short-circuiting. An invalid operand is an error
    // only when an installed node actually evaluates it.
    let mut parsed_filters = Vec::with_capacity(filters.len());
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
    // loadActual preserves the logical path for a global root Link.
    // Its children belong to the physical target, even for parseable output.
    let global_target = if cfg!(unix) && global && !lock_only {
        cwd.canonicalize().ok().filter(|target| target != &cwd)
    } else {
        None
    };
    let modules_root = global_target.as_deref().unwrap_or(&cwd);
    if json && let Some(target) = &global_target {
        let resolved = link_resolved(&cwd.to_string_lossy(), &target.to_string_lossy());
        output["resolved"] = json!(resolved);
        if long {
            output["name"] = json!(root_name);
        }
    } else if display_name && !root_name.is_empty() {
        output["name"] = json!(root_name);
    }
    if long && json {
        details(&mut output, root, &cwd, lock_only, None, None)?;
        if global_target.is_some() {
            // The global wildcard requests exist on the target only.
            output["_dependencies"] = json!({});
        }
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
    let mut pending = BTreeMap::<usize, Vec<String>>::new();
    let mut invalid_reasons = BTreeMap::<&str, String>::new();
    let mut cursor = 0;
    while cursor < items.len() {
        let parent_idx = cursor;
        cursor += 1;
        let Some(parent) = items[parent_idx].node else {
            continue;
        };
        // treeverse visits the original node when it reaches the front
        // of the queue. A preceding sibling can have exposed an invalid
        // incoming edge since discovery, but later siblings cannot change
        // its already-rendered item.
        let item = &mut items[parent_idx];
        if let Some((label_at, field_at)) = item.invalid_at
            && let Some(invalid) = invalid_reasons.get(parent.location.as_str())
        {
            item.label.insert_str(
                label_at,
                &format!(" {}", display.paint(31, &format!("invalid: {invalid}"))),
            );
            let fields = item
                .output
                .as_object_mut()
                .expect("listing output is an object");
            if fields.contains_key("invalid") {
                fields.insert("invalid".into(), json!(invalid));
            } else {
                fields.shift_insert(field_at, "invalid".into(), json!(invalid));
            }
            if item.include {
                let path = node_path(&cwd, &parent.location);
                pending
                    .entry(parent_idx)
                    .or_default()
                    .insert(0, format!("invalid: {} {}", id(parent), path.display()));
            }
        }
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
            // ls.js filterBySelectedWorkspaces reads edge.to.isWorkspace
            // before filtering by edge type, even for an optional request.
            if workspaces_disabled && edge.from.is_empty() && edge.to.is_none() {
                return Err("Cannot read properties of null (reading 'isWorkspace')".into());
            }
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
        // npm compares the complete pkgid before claiming a shared package.
        // The separator matters: remark-gfm@1 precedes remark@1.
        let mut children = children
            .into_iter()
            .map(|(name, (node, edge))| {
                let label = node.map_or_else(
                    || {
                        format!(
                            "{name}@{}",
                            edge.map(|e| e.display_spec(&cwd)).unwrap_or_default()
                        )
                    },
                    id,
                );
                (label, name, node, edge)
            })
            .collect::<Vec<_>>();
        children.sort_by(|a, b| modpkg_arborist::printable::compare_english(&a.0, &b.0));
        for (mut label, name, node, edge) in children {
            let mut include = filters.is_empty();
            if let Some(n) = node {
                for (i, operand) in filters.iter().enumerate() {
                    if i == parsed_filters.len() {
                        parsed_filters.push(
                            modpkg_npm_package_arg::npa(operand, &cwd)
                                .map_err(|e| format!("{}: {}", e.code, e.message))?,
                        );
                    }
                    if matches_operand(n, &parsed_filters[i], &cwd) {
                        include = true;
                        break;
                    }
                }
            }
            let mut output = json!({});
            let mut issues = Vec::new();
            let mut deduped = false;
            let mut invalid_at = None;
            if let Some(n) = node {
                deduped = !seen.insert(n.location.as_str());
                let meta = hidden
                    .and_then(|lock| lock.packages.get(&n.location))
                    .unwrap_or(&Value::Null);
                let resolved = n.package["resolved"]
                    .as_str()
                    .or_else(|| {
                        n.package["_resolved"].as_str().filter(|_| {
                            !missing_public_lock
                                || !edge.is_some_and(|e| n.uncorroborated_github_shorthand(e))
                        })
                    })
                    .or_else(|| meta["resolved"].as_str())
                    .or_else(|| {
                        n.errors
                            .iter()
                            .any(|e| e.code == "ENOENT")
                            .then(|| missing.get(&n.location).map(String::as_str))
                            .flatten()
                    });
                let git = resolved.filter(|s| s.starts_with("git+"));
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
                    } else if (lock_only
                        || resolved.is_some_and(modpkg_pacote::file::archive_suffix))
                        && let Some(file) = n.virtual_file_resolution(&cwd)
                    {
                        output["resolved"] = json!(file);
                    } else if let Some(url) = resolved {
                        output["resolved"] = json!(url);
                    }
                    output["overridden"] = json!(tree.overridden(n));
                }
                if long && json {
                    let manifest_integrity = (!headerless)
                        .then(|| manifest_integrities.get(&n.location))
                        .flatten()
                        .filter(|_| {
                            n.package["resolved"].as_str().is_some_and(|raw| {
                                modpkg_npm_registry_fetch::in_registry(
                                    config.registry_for(n.package_name()),
                                    raw,
                                )
                            })
                        });
                    details(
                        &mut output,
                        n,
                        modules_root,
                        lock_only,
                        display_lock,
                        manifest_integrity,
                    )?;
                }
                let path = node_path(modules_root, &n.location);
                if let Some(e) = edge
                    && !tree.edge_valid_with_install_links(e, install_links)
                    && !n.inspection_root_tarball(&cwd, e)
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
                // A duplicate is a snapshot of the original at discovery.
                if deduped && let Some(invalid) = invalid_reasons.get(n.location.as_str()) {
                    label.push_str(&format!(
                        " {}",
                        display.paint(31, &format!("invalid: {invalid}"))
                    ));
                    output["invalid"] = json!(invalid);
                    issues.push(format!("invalid: {} {}", id(n), path.display()));
                }
                // Human labels place invalid before extraneous, while the
                // JSON field is added after the extraneous flag.
                let invalid_label_at = label.len();
                if !global && flags[n.location.as_str()].extraneous && !deduped && !n.is_top() {
                    label.push_str(&format!(" {}", display.paint(31, "extraneous")));
                    output["extraneous"] = json!(true);
                    issues.push(format!("extraneous: {} {}", id(n), path.display()));
                }
                if !deduped {
                    invalid_at = Some((
                        invalid_label_at,
                        output
                            .as_object()
                            .expect("listing output is an object")
                            .len(),
                    ));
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
                // ls.js getHumanOutputItem reads the missing node's package
                // before positional filtering, including optional edges.
                if long && !parseable && !json {
                    return Err(
                        "Cannot read properties of undefined (reading 'description')".into(),
                    );
                }
                let first_missing = !std::mem::replace(&mut seen_missing, true);
                let optional = if e.optional() { "OPTIONAL " } else { "" };
                let message = display.paint(
                    if e.optional() { 33 } else { 31 },
                    &format!("UNMET {optional}DEPENDENCY"),
                );
                label = format!("{message} {label}");
                if !e.optional() {
                    let required = e.display_spec(&cwd);
                    if first_missing {
                        // mapEdgesToNodes keeps the unmodified pkgid in
                        // diagnostics, but defaults an empty request to '*'.
                        output["required"] = json!(if required.is_empty() {
                            "*"
                        } else {
                            required.as_ref()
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
                pending.insert(items.len(), issues);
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
    let mut problems = Vec::new();
    for (index, issues) in pending {
        items[index].output["problems"] = json!(issues);
        for issue in issues {
            if !problems.contains(&issue) {
                problems.push(issue);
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
            modpkg_cli::display::pretty_json(&items[0].output).map_err(|e| e.to_string())?
        );
        exit.written = true;
    } else if parseable {
        let mut printed = false;
        for item in items.iter().filter(|i| i.include) {
            let Some(n) = item.node else {
                continue;
            };
            let mut line = if n.location.is_empty() {
                cwd.display().to_string()
            } else {
                node_path(modules_root, &n.location).display().to_string()
            };
            if long {
                if n.location.is_empty() {
                    line.push_str(&format!(
                        ":{root_name}@{}",
                        n.version.as_deref().unwrap_or_default()
                    ));
                } else {
                    line.push_str(&format!(":{}", id(n)));
                }
                if n.location.is_empty()
                    && let Some(target) = &global_target
                {
                    line.push_str(&format!(":{}", target.display()));
                } else if let Some(target) = &n.target {
                    line.push_str(&format!(":{}", node_path(modules_root, target).display()));
                }
                if item.output["extraneous"] == true {
                    line.push_str(":EXTRANEOUS");
                }
                // parseableOutput reads the final seenNodes map directly.
                if invalid_reasons.contains_key(n.location.as_str()) {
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
        if global_target.is_some() {
            display.line(&format!("{} -> ./", cwd.display()));
        } else if !display_name || root_name.is_empty() || global {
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
