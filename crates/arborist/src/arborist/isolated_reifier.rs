//! RFC 0042 placement plan from npm/cli lib/arborist/isolated-reifier.js.
use crate::node::{dependency_entries, dependency_metadata, optional_peer};
use crate::{Error, Flags, ReifyOptions, Tree};
use indexmap::{IndexMap, IndexSet};

/// Installation paths are relative to the project, using '/' on all platforms.
#[derive(Debug, Default)]
pub struct IsolatedTree {
    /// Physical package locations mapped to the source node in the ideal tree.
    pub packages: IndexMap<String, String>,
    /// Physical link locations mapped to physical package or local targets.
    pub links: IndexMap<String, String>,
    /// Project-relative workspace and local directory targets.
    pub workspaces: IndexSet<String>,
    // Root links created by the workspace pass for optional local
    // dependencies have no corresponding #processDeps traversal.
    deferred_root_links: HashSet<String>,
}

/// A store dependency excluded from the physical installation. Only a
/// previously existing exact link between these computed slots can survive.
pub(super) struct OmittedLink {
    pub owner: String,
    pub location: String,
    pub target: String,
}

/// A read-only projection can display npm's normalized store paths without
/// authorizing an installation with invalid source metadata.
#[derive(Debug)]
pub struct IsolatedPreview {
    pub layout: IsolatedTree,
    pub diagnostics: Vec<Error>,
}

impl IsolatedPreview {
    /// CLI previews must report the same invalid input as physical installs.
    pub fn into_checked(self) -> Result<IsolatedTree, Error> {
        match self.diagnostics.into_iter().next() {
            Some(error) => Err(error),
            None => Ok(self.layout),
        }
    }
}

use crate::{EdgeType, Node};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use sha3::{
    digest::{ExtendableOutput, Update, XofReader},
    Shake256,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::Path,
};

struct Dependency<'a> {
    name: &'a str,
    target: &'a str,
    optional_local: bool,
}

struct Proxy<'a> {
    node: &'a Node,
    package_name: &'a str,
    dependencies: Vec<Dependency<'a>>,
    resolved: String,
}

fn check_name(name: &str) -> Result<(), Error> {
    let loc = format!("node_modules/{name}");
    super::reify::validate_parents(&loc, |candidate| candidate == loc)
}

// npm's nameFromFolder keeps only the final folder and an immediately
// preceding scope. Validate the resulting component with the same rules
// as an ordinary package name before using it in any projected path.
fn folder_name(raw: &str) -> Result<&str, Error> {
    let (parent, leaf) = raw.rsplit_once('/').unwrap_or(("", raw));
    let scope = parent.rsplit('/').next().unwrap_or_default();
    let name = if scope.starts_with('@') {
        &raw[parent.len() - scope.len()..]
    } else {
        leaf
    };
    check_name(name)?;
    Ok(name)
}

pub(super) fn check_local(loc: &str) -> Result<(), Error> {
    if !loc.is_empty()
        && loc.split('/').any(|p| {
            p.starts_with('.')
                || p.is_empty()
                || p.contains(['\\', ':', '\0'])
                || p.eq_ignore_ascii_case("node_modules")
        })
    {
        return Err(Error::new("EINVALIDLOCATION", loc));
    }
    Ok(())
}

fn check_version(version: &str) -> Result<(), Error> {
    if version.contains(['/', '\\', ':', '\0']) || version.chars().any(char::is_control) {
        return Err(Error::new("EINVALIDLOCATION", version));
    }
    Ok(())
}

impl Node {
    /// A standalone local link has no resolved URL. Only a dependency-free
    /// target has a complete store identity without a projected graph.
    pub fn isolated_leaf_key(&self) -> Option<String> {
        if !self.is_top() || !self.edges_out.is_empty() {
            return None;
        }
        let mut graph = Graph::new();
        graph.insert(
            "",
            Proxy {
                node: self,
                package_name: self.package_name(),
                dependencies: Vec::new(),
                resolved: "null".into(),
            },
        );
        Some(get_key(&graph, ""))
    }

    /// Automatic workspace edges are visible to the linked root only when
    /// the root declares a dependency in a section retained by omit.
    pub fn declares_isolated_dependency(&self, name: &str, omit: Flags) -> bool {
        [
            ("dependencies", false),
            ("devDependencies", omit.dev),
            ("optionalDependencies", omit.optional),
            ("peerDependencies", omit.peer),
        ]
        .iter()
        .any(|(field, skip)| {
            if *skip {
                return false;
            }
            let value = &self.package[*field];
            // Both #linkActualWorkspaces and #rootDeclaredDeps collect
            // Object.keys(Object.assign(...)). Strings contribute their
            // UTF-16 indices even when _loadDeps ignores a peer string.
            if let Some(text) = value.as_str() {
                return modpkg_run_script::array_index(name)
                    .is_some_and(|index| text.encode_utf16().nth(index as usize).is_some());
            }
            dependency_metadata(value, name).is_some()
        })
    }
}

fn resolved(node: &Node, base: &Path) -> String {
    // load-virtual.js #loadNode canonicalizes lock URLs before getKey
    // reads node.resolved. Do not rewrite the public lock entry itself.
    crate::consistent_resolve::consistent_resolve(node.package.get("resolved"), base, None, false)
        .or_else(|| node.resolved_from(base))
        .unwrap_or_else(|| "null".into())
}

type Graph<'a> = IndexMap<&'a str, Proxy<'a>>;

struct Projection<'a> {
    plan: IsolatedTree,
    graph: Graph<'a>,
    // Multiple logical packages can map to one physical store identity.
    aliases: HashMap<&'a str, &'a str>,
}

/// Port of getKey. treeverse visits each proxy once, assigning shared
/// descendants to the first branch that reached them (including cycles).
fn get_key(graph: &Graph<'_>, start: &str) -> String {
    let node = graph[start].node;
    let mut seen = HashSet::new();
    let mut stack = vec![(start, 0, false)];
    let mut branch = String::new();
    let mut deps = Vec::new();
    while let Some((loc, len, optional_local)) = stack.pop() {
        // npm caches external and workspace proxies separately. One workspace
        // can occur in both roles on different paths from a registry package.
        if !seen.insert((loc, optional_local)) {
            continue;
        }
        branch.truncate(len);
        let proxy = &graph[loc];
        let next = proxy.node;
        if !branch.is_empty() {
            branch.push_str("->");
        }
        branch.push_str(proxy.package_name);
        branch.push('@');
        // Only the ordinary workspace proxy has no version property.
        branch.push_str(if next.is_top() && !optional_local {
            "undefined"
        } else {
            next.version()
        });
        let mut record = format!("{branch}::{}", proxy.resolved);
        if let Some(integrity) = next.package["patched"]["integrity"].as_str() {
            record.push_str("::patch:");
            record.push_str(integrity);
        }
        deps.push(record);
        for child in proxy.dependencies.iter().rev() {
            stack.push((child.target, branch.len(), child.optional_local));
        }
    }
    deps.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let mut hash = Shake256::default();
    hash.update(deps.join(",").as_bytes());
    let mut digest = [0u8; 16];
    hash.finalize_xof().read(&mut digest);
    let suffix = if node.package["patched"].is_object() {
        "+patch"
    } else {
        ""
    };
    format!(
        "{}@{}-{}{suffix}",
        graph[start].package_name,
        if node.is_top() {
            "undefined"
        } else {
            node.version()
        },
        URL_SAFE_NO_PAD.encode(digest)
    )
}

impl IsolatedTree {
    // makeIdealGraph walks a stack initialized with the root followed by
    // its fsChildren. Rank only materialized sources so omitted proxies
    // cannot change order and bundled records remain at the end.
    fn order_packages(&mut self, graph: &Graph<'_>, aliases: &HashMap<&str, &str>) {
        let mut ranks: HashMap<_, _> = self
            .packages
            .values()
            .filter_map(|source| graph.get_key_value(source.as_str()))
            .map(|(&location, _)| (location, usize::MAX))
            .collect();
        fn children(node: &Node) -> impl Iterator<Item = &str> {
            node.edges_out
                .values()
                .filter_map(|edge| edge.to.as_deref())
        }
        let mut stack = Vec::new();
        for owner in std::iter::once("").chain(self.workspaces.iter().map(String::as_str)) {
            if let Some(proxy) = graph.get(owner) {
                stack.extend(children(proxy.node));
            }
        }
        let mut rank = 0;
        while let Some(loc) = stack.pop() {
            // makeIdealGraph walks every logical alias. The first visit
            // determines output order, independently of which source
            // was selected for extraction.
            let source = aliases.get(loc).copied().unwrap_or(loc);
            let Some(slot) = ranks.get_mut(source) else {
                continue;
            };
            if *slot != usize::MAX {
                continue;
            }
            if let Some(proxy) = graph.get(loc) {
                *slot = rank;
                rank += 1;
                stack.extend(children(proxy.node));
            }
        }
        let position = |source: &str| ranks.get(source).copied().unwrap_or(usize::MAX);
        self.packages
            .sort_by(|_, a, _, b| position(a).cmp(&position(b)));
    }

    // #processEdges expands each store key once, even if two aliases
    // reach the same child packages through different dependency names.
    // Run after validating all link destinations so a conflicting target
    // is still rejected, even when the later alias would be skipped.
    fn retain_first_alias_links<'a>(
        &mut self,
        graph: &Graph<'a>,
        aliases: &HashMap<&'a str, &'a str>,
        paths: &HashMap<&'a str, (String, String)>,
    ) {
        if aliases.keys().all(|&p| graph[p].dependencies.is_empty()) {
            return;
        }
        let mut selected = HashMap::new();
        let mut stack: Vec<_> = self.workspaces.iter().rev().map(String::as_str).collect();
        stack.push("");
        while let Some(loc) = stack.pop() {
            if !paths.contains_key(loc) {
                continue;
            }
            let canonical = aliases.get(loc).copied().unwrap_or(loc);
            let std::collections::hash_map::Entry::Vacant(slot) = selected.entry(canonical) else {
                continue;
            };
            slot.insert(loc);
            // The stack pops local proxies before the external groups.
            let deps = &graph[loc].dependencies;
            for local in [false, true] {
                for dep in deps.iter().rev() {
                    if !dep.optional_local && graph[dep.target].node.is_top() == local {
                        stack.push(dep.target);
                    }
                }
            }
        }
        let mut discarded = HashSet::new();
        for (&loc, proxy) in graph {
            let canonical = aliases.get(loc).copied().unwrap_or(loc);
            let Some(&winner) = selected.get(canonical) else {
                continue;
            };
            if winner == loc {
                continue;
            }
            let kept: HashSet<_> = graph[winner]
                .dependencies
                .iter()
                .map(|dep| dep.name)
                .collect();
            for dep in &proxy.dependencies {
                if !kept.contains(dep.name) {
                    discarded.insert(format!("{}/{}", paths[loc].0, dep.name));
                }
            }
        }
        if !discarded.is_empty() {
            self.links.retain(|path, _| !discarded.contains(path));
        }
    }

    /// Return link actions in isolated-reifier.js processEdges order. Each
    /// target's outgoing edges precede its incoming link, and shared targets
    /// (including cycles) are expanded only once. The physical plan keeps
    /// its insertion order independently of the CLI's depth-first diff.
    pub fn ordered_links(&self) -> Vec<(&str, &str)> {
        enum Step<'a> {
            Visit(&'a str),
            Emit(&'a str, &'a str),
        }
        let mut outgoing: HashMap<_, Vec<_>> = HashMap::new();
        for (link, target) in &self.links {
            let owner = link.rsplit_once("/node_modules/").map_or("", |(p, _)| p);
            outgoing
                .entry(owner)
                .or_default()
                .push((link.as_str(), target.as_str()));
        }
        let mut result = Vec::with_capacity(self.links.len());
        let mut stack: Vec<_> = self
            .workspaces
            .iter()
            .rev()
            .map(|path| Step::Visit(path))
            .collect();
        stack.push(Step::Visit(""));
        while let Some(step) = stack.pop() {
            match step {
                Step::Emit(link, target) => result.push((link, target)),
                Step::Visit(owner) => {
                    let Some(mut edges) = outgoing.remove(owner) else {
                        continue;
                    };
                    // #processEdges visits local dependencies before the
                    // external groups. Keep this stable ordering separate
                    // from getKey, where external dependencies come first.
                    edges.sort_by_key(|(_, target)| target.starts_with("node_modules/.store/"));
                    for (link, target) in edges.into_iter().rev() {
                        stack.push(Step::Emit(link, target));
                        if owner.is_empty() && self.deferred_root_links.contains(link) {
                            continue;
                        }
                        let slot = target.rsplit_once("/node_modules/");
                        stack.push(Step::Visit(slot.map_or(target, |(path, _)| path)));
                    }
                }
            }
        }
        result
    }
}

impl Tree {
    pub fn isolated_tree(
        &self,
        omit: Flags,
        inert: &IndexSet<String>,
    ) -> Result<IsolatedTree, Error> {
        self.isolated_tree_at(Path::new(""), omit, inert)
    }

    /// Build a physical layout without mutating the logical graph or touching
    /// disk. Supply the project directory for file: archive store identities.
    pub fn isolated_tree_at(
        &self,
        base: &Path,
        omit: Flags,
        inert: &IndexSet<String>,
    ) -> Result<IsolatedTree, Error> {
        let options = ReifyOptions {
            omit,
            ..Default::default()
        };
        self.isolated_layout(base, options, inert, None, None)
    }

    /// Use the same script policy for the diff, reuse check and publication.
    pub fn isolated_tree_with_options(
        &self,
        base: &Path,
        options: ReifyOptions,
        inert: &IndexSet<String>,
    ) -> Result<IsolatedTree, Error> {
        self.isolated_layout(base, options, inert, None, None)
    }

    /// Inspect normalized linked paths and any original name errors.
    /// This does not change the logical tree, lock data or extraction source.
    pub fn preview_isolated_tree_at(
        &self,
        base: &Path,
        omit: Flags,
        inert: &IndexSet<String>,
    ) -> Result<IsolatedPreview, Error> {
        let mut diagnostics = Vec::new();
        let options = ReifyOptions {
            omit,
            ..Default::default()
        };
        let layout = self.isolated_layout(base, options, inert, Some(&mut diagnostics), None)?;
        Ok(IsolatedPreview {
            layout,
            diagnostics,
        })
    }

    /// Report packages in npm's isolated graph order. Local links have no
    /// store directory, so text output also needs their proxy identities.
    pub fn isolated_diff(
        &self,
        base: &Path,
        options: ReifyOptions,
        inert: &IndexSet<String>,
        include_keys: bool,
    ) -> Result<(IsolatedTree, HashMap<String, String>), Error> {
        let Projection {
            mut plan,
            graph,
            aliases,
        } = self.project_isolated(base, options, inert, None, None)?;
        // makeIdealGraph seeds its stack with the root's fsChildren in
        // inventory order. The physical planner queues workspaces first
        // and discovers ordinary file links later. Only adjust diff order.
        if plan.workspaces.len() > 1
            && plan.workspaces.iter().all(|loc| {
                self.fs_parent_of(loc)
                    .is_some_and(|parent| parent.location.is_empty())
            })
        {
            plan.workspaces
                .sort_by_key(|loc| self.inventory.nodes.get_index_of(loc));
        }
        plan.order_packages(&graph, &aliases);
        let mut keys = HashMap::new();
        if !include_keys {
            return Ok((plan, keys));
        }
        for target in plan.links.values() {
            if !plan.packages.contains_key(target) && !keys.contains_key(target) {
                keys.insert(target.clone(), get_key(&graph, target));
            }
        }
        Ok((plan, keys))
    }

    pub(super) fn isolated_layout(
        &self,
        base: &Path,
        options: ReifyOptions,
        inert: &IndexSet<String>,
        diagnostics: Option<&mut Vec<Error>>,
        omitted_links: Option<&mut Vec<OmittedLink>>,
    ) -> Result<IsolatedTree, Error> {
        self.project_isolated(base, options, inert, diagnostics, omitted_links)
            .map(|projection| projection.plan)
    }

    fn project_isolated(
        &self,
        base: &Path,
        options: ReifyOptions,
        inert: &IndexSet<String>,
        mut diagnostics: Option<&mut Vec<Error>>,
        mut omitted_links: Option<&mut Vec<OmittedLink>>,
    ) -> Result<Projection<'_>, Error> {
        let root = self
            .root()
            .ok_or_else(|| Error::new("EUSAGE", "Missing project root"))?;
        let omit = options.omit;
        let mut plan = IsolatedTree::default();
        let mut graph = Graph::new();
        let mut queue = VecDeque::from([root]);
        let mut bundles = VecDeque::new();
        // npm builds the external store from surviving nodes, but calculates
        // each store key from the dependency proxies before physical pruning.
        let mut identities = VecDeque::new();
        let mut virtual_only = HashSet::new();
        let flags =
            (omit.dev || omit.optional || omit.peer).then(|| self.calc_dep_flags(Flags::default()));
        let excluded = |to: &str| {
            flags
                .as_ref()
                .and_then(|all| all.get(to))
                .is_some_and(|flag| self.should_omit_at(to, *flag, omit))
        };
        for (loc, node) in self.inventory.iter() {
            if node.is_top()
                && !loc.is_empty()
                && self.is_workspace(node)
                && !node.inert()
                && !inert.contains(loc)
            {
                queue.push_back(node);
            }
        }
        loop {
            let (node, materialize) = if let Some(node) = queue.pop_front() {
                (node, true)
            } else if let Some(node) = identities.pop_front() {
                (node, false)
            } else {
                break;
            };
            let loc = node.location.as_str();
            if graph.contains_key(loc) {
                continue;
            }
            if !materialize {
                virtual_only.insert(loc);
            }
            let owner = loc.is_empty() || self.is_workspace(node);
            let mut package_name = node.package_name();
            if loc.starts_with("../") {
                // External file: dependencies are link targets only. Never
                // put them in the publication set or build a subtree there.
                if root
                    .directories()
                    .and_then(|dirs| dirs.sibling(loc))
                    .is_none()
                    || !node.is_top()
                    || node.target.is_some()
                    || loc.strip_prefix("../") != Some(node.package_name())
                {
                    return Err(Error::new("EINVALIDLOCATION", loc));
                }
                // Only direct requests may report a blocked sibling hook.
                // Workspace edges must not introduce external builds.
                let direct = root
                    .edges_out
                    .get(package_name)
                    .and_then(|edge| self.inventory.get(edge.to.as_deref()?))
                    .is_some_and(|link| link.target.as_deref() == Some(loc));
                if node.edges_out.values().any(|edge| edge.to.is_some())
                    || (!options.no_bin_links
                        && (!node.package["bin"].is_null()
                            || !node.package["directories"]["bin"].is_null()))
                    || (!options.ignore_scripts
                        && (node.package["gypfile"] == true
                            || node.package["hasInstallScript"] == true
                            || (!direct
                                && ["preinstall", "install", "postinstall", "prepare"]
                                    .iter()
                                    .any(|key| node.package["scripts"][*key].is_string()))))
                    || !super::bundles::names(&node.package)?.is_empty()
                {
                    return Err(Error::new("ENOTSUP", format!("External build at {loc}")));
                }
                // External manifests remain visible in both locks. Never
                // synthesize a consumer link under the sibling, even for
                // metadata-only peers or legacy peer resolution.
                graph.insert(
                    loc,
                    Proxy {
                        node,
                        package_name,
                        dependencies: Vec::new(),
                        resolved: resolved(node, base),
                    },
                );
                continue;
            } else if node.is_top() {
                check_local(loc)?;
                if !loc.is_empty() {
                    plan.workspaces.insert(loc.into());
                }
            } else {
                if let Err(error) = check_name(package_name) {
                    let Some(messages) = diagnostics.as_deref_mut() else {
                        return Err(error);
                    };
                    messages.push(error);
                    package_name = folder_name(package_name)?;
                }
                check_version(node.version())?;
            }
            let bundled = super::bundles::names(&node.package)?;
            let mut required = Vec::new();
            let mut local = Vec::new();
            let mut optional = Vec::new();
            let mut names = HashSet::new();
            let mut unlinked = Vec::new();
            // #assignCommonProperties uses the declared edge names
            // for legacy peers, but the resolved target names for
            // metadata-only peers. A local link can change the name.
            let peer_meta = &node.package["peerDependenciesMeta"];
            let has_meta = peer_meta.is_object() || peer_meta.is_array();
            let mut resolved_names = HashSet::new();
            let mut add = |to: &str, is_optional: bool, meta: Option<&str>| -> Result<(), Error> {
                if meta.is_some_and(|name| resolved_names.contains(name)) {
                    return Ok(());
                }
                let Some(link) = self.inventory.get(to) else {
                    return Ok(());
                };
                let omit_node = excluded(to);
                let omitted = inert.contains(to) || omit_node;
                if omitted && (owner || link.is_top() || link.target.is_some() || !omit_node) {
                    return Ok(());
                }
                let target = link.target.as_deref().unwrap_or(to);
                let Some(dep) = self.inventory.get(target) else {
                    return Err(Error::new("EMISSINGTARGET", target));
                };
                if has_meta && meta.is_none() {
                    resolved_names.insert(dep.name.as_str());
                }
                // An omitted store node still counts already planned workspaces
                // in its key, even when one closes a cycle. Never discover a
                // new local directory while walking identities alone.
                if dep.inert()
                    || (!materialize && dep.is_top() && !plan.workspaces.contains(target))
                    || (!omitted && inert.contains(target))
                    || self.is_archive_member(dep)
                    || (meta.is_some() && dep.is_top())
                {
                    return Ok(());
                }
                if target.starts_with("../")
                    && !(owner
                        && link.target.is_some()
                        && node.edges_out.get(&link.name).is_some_and(|edge| {
                            edge.to.as_deref() == Some(to)
                                && edge.name == dep.package_name()
                                && self.edge_valid(edge)
                        }))
                {
                    return Err(Error::new("EINVALIDLOCATION", target));
                }
                let name = if dep.is_top() {
                    dep.package_name()
                } else {
                    dep.name.as_str()
                };
                check_name(name)?;
                let edge = Dependency {
                    name,
                    target: dep.location.as_str(),
                    optional_local: is_optional
                        && dep.is_top()
                        && !target.is_empty()
                        && !target.starts_with("../"),
                };
                if is_optional {
                    optional.push(edge);
                } else if dep.is_top() {
                    local.push(edge);
                } else {
                    required.push(edge);
                }
                if materialize && !omitted {
                    queue.push_back(dep);
                } else {
                    identities.push_back(dep);
                }
                Ok(())
            };
            for edge in node.edges_out.values() {
                let Some(to) = edge.to.as_deref() else {
                    continue;
                };
                // #assignCommonProperties and #createBundledTree test
                // edge.to.name, preserving the installed child's spelling
                // after a case-insensitive lookup.
                let in_bundle = !bundled.is_empty()
                    && self
                        .inventory
                        .get(to)
                        .is_some_and(|child| bundled.contains(&child.name));
                // #createBundledTree collects physical children independently
                // of the proxy links omitted by #assignCommonProperties.
                // Explicitly inert locations are still filtered below.
                if in_bundle {
                    if node.is_top() {
                        bundles.push_back(to);
                    }
                    continue;
                }
                if owner
                    && (edge.kind == EdgeType::Dev && omit.dev
                        || edge.optional() && omit.optional
                        || edge.peer() && omit.peer)
                {
                    // An optional and a peer edge can both be omitted while
                    // their shared provider is neither optional nor a peer.
                    // Keep its store package without creating either link.
                    if inert.contains(to) || excluded(to) {
                        continue;
                    }
                    if let Some(dep) = self.inventory.get(to).filter(|dep| {
                        !dep.inert()
                            && !dep.is_top()
                            && dep.target.is_none()
                            && !self.is_archive_member(dep)
                    }) {
                        unlinked.push(dep);
                    }
                    continue;
                }
                // #assignCommonProperties filters nonoptional root
                // dependencies by the workspace target's package name.
                // A file alias must not restore an undeclared workspace
                // or one omitted through its own declaration.
                if loc.is_empty()
                    && !edge.optional()
                    && self.inventory.get(to).is_some_and(|link| {
                        let target = link
                            .target
                            .as_deref()
                            .and_then(|loc| self.inventory.get(loc))
                            .unwrap_or(link);
                        (edge.workspace() || target.is_top() && self.is_workspace(target))
                            && !root.declares_isolated_dependency(target.package_name(), omit)
                    })
                {
                    // npm still counts this automatic edge in the legacy peer
                    // fallback. It must not restore a suppressed root link.
                    if self.legacy_peer_deps {
                        names.insert(edge.name.as_str());
                    }
                    continue;
                }
                add(to, edge.optional(), None)?;
                if self.legacy_peer_deps {
                    names.insert(edge.name.as_str());
                }
            }
            for field in ["peerDependencies", "peerDependenciesMeta"] {
                if field == "peerDependencies" && !self.legacy_peer_deps {
                    continue;
                }
                // Both for-in loops in #assignCommonProperties enumerate
                // integer keys first. The first path to a shared dependency
                // is part of the store key, even after the records are sorted.
                let meta = field == "peerDependenciesMeta";
                // Legacy lookup needs only the property names, including
                // UTF-16 positions in a string. Avoid building a list of
                // values: the loop resolves providers already in the tree.
                let value = &node.package[field];
                let indices = value
                    .as_str()
                    .filter(|_| !meta)
                    .into_iter()
                    .flat_map(str::encode_utf16)
                    .enumerate()
                    .map(|(i, _)| (std::borrow::Cow::Owned(i.to_string()), value));
                for (key, entry) in dependency_entries(value).chain(indices) {
                    let name = key.as_ref();
                    if meta && !optional_peer(entry) || !meta && names.contains(name) {
                        continue;
                    }
                    if let Some(to) = self.resolve(loc, name).filter(|to| to != loc) {
                        add(&to, meta, meta.then_some(name))?;
                    }
                }
            }
            queue.extend(unlinked);
            required.extend(local);
            required.extend(optional);
            graph.insert(
                loc,
                Proxy {
                    node,
                    package_name,
                    dependencies: required,
                    resolved: resolved(node, base),
                },
            );
        }
        let mut paths = HashMap::new();
        let mut aliases = HashMap::new();
        for (loc, proxy) in &graph {
            if virtual_only.contains(loc) {
                continue;
            }
            let node = proxy.node;
            let (folder, path) = if node.is_top() {
                let folder = if loc.is_empty() {
                    "node_modules".into()
                } else {
                    format!("{loc}/node_modules")
                };
                (folder, loc.to_string())
            } else {
                let folder = format!("node_modules/.store/{}/node_modules", get_key(&graph, loc));
                let path = format!("{folder}/{}", proxy.package_name);
                let source = plan
                    .packages
                    .entry(path.clone())
                    .or_insert_with(|| loc.to_string());
                if source.as_str() != *loc {
                    let canonical = graph[source.as_str()].node;
                    aliases.insert(*loc, canonical.location.as_str());
                }
                (folder, path)
            };
            paths.insert(*loc, (folder, path));
        }
        // Project and workspace bundles stay at their logical locations.
        // Bundles inside registry archives arrive with the parent extraction.
        while let Some(loc) = bundles.pop_front() {
            let Some(node) = self.inventory.get(loc) else {
                continue;
            };
            if inert.contains(loc)
                || node.inert()
                || node.is_top()
                || node.target.is_some()
                || self.is_archive_member(node)
                || plan.packages.contains_key(loc)
            {
                continue;
            }
            let relative = if let Some((parent, _)) = loc.split_once("/node_modules/") {
                if plan.workspaces.contains(parent) {
                    &loc[parent.len() + 1..]
                } else {
                    loc
                }
            } else {
                loc
            };
            super::reify::validate_parents(relative, |_| true)?;
            plan.packages.insert(loc.to_string(), loc.to_string());
            bundles.extend(
                node.edges_out
                    .values()
                    .filter_map(|edge| edge.to.as_deref()),
            );
        }
        let mut used: HashSet<_> = plan
            .packages
            .keys()
            .map(|loc| loc.to_ascii_lowercase())
            .collect();
        for (loc, proxy) in &graph {
            if virtual_only.contains(loc) {
                continue;
            }
            let folder = &paths[loc].0;
            for dep in &proxy.dependencies {
                // #processDeps looks for optional targets in the store. A
                // local directory has no store slot. createIsolatedTree still
                // publishes a root link for its declared package name.
                if dep.optional_local
                    && (!loc.is_empty() || !root.declares_isolated_dependency(dep.name, omit))
                {
                    continue;
                }
                if virtual_only.contains(dep.target) {
                    let records = omitted_links.as_deref_mut();
                    if let Some(records) = records.filter(|_| !proxy.node.is_top()) {
                        let identity = get_key(&graph, dep.target);
                        let name = graph[dep.target].package_name;
                        records.push(OmittedLink {
                            owner: paths[loc].1.clone(),
                            location: format!("{folder}/{}", dep.name),
                            target: format!("node_modules/.store/{identity}/node_modules/{name}"),
                        });
                    }
                    continue;
                }
                let link = format!("{folder}/{}", dep.name);
                let target = &paths[dep.target].1;
                if link == *target || plan.links.get(&link) == Some(target) {
                    continue;
                }
                if !used.insert(link.to_ascii_lowercase()) {
                    return Err(Error::new(
                        "EINVALIDLOCATION",
                        format!("Conflicting isolated link at {link}"),
                    ));
                }
                if loc.is_empty() && dep.optional_local {
                    plan.deferred_root_links.insert(link.clone());
                }
                plan.links.insert(link, target.clone());
            }
        }
        plan.retain_first_alias_links(&graph, &aliases, &paths);
        Ok(Projection {
            plan,
            graph,
            aliases,
        })
    }
}

// npm/cli 7acc3775 isolated-reifier.js #externalProxy and getKey read
// Node.version from the current manifest. Replacing a transitive version
// changes both its own store path and the consuming package's key.
#[cfg(test)]
#[test]
fn isolated_keys_follow_live_package_versions() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    fn project(tree: &Tree) -> IsolatedTree {
        tree.isolated_tree(Flags::default(), &IndexSet::new())
            .unwrap()
    }

    let build = |version: &str| {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"dependencies":{"a":"1"}},
                "node_modules/a":{"version":"1.0.0","dependencies":{"b":"*"}},
                "node_modules/b":{"version":version}
            }
        }))
        .unwrap();
        Arborist::load_from_shrinkwrap(lock, None).unwrap()
    };
    let mut edited = build("1.0.0");
    let original = project(&edited);
    edited.inventory.nodes["node_modules/b"].package["version"] = json!("2.0.0");
    let actual = project(&edited);
    let expected = project(&build("2.0.0"));
    // npm 11.21.3 createIsolatedTree() before and after editing b.
    assert_eq!(
        original.links["node_modules/a"],
        "node_modules/.store/a@1.0.0-8-RQu0SAuIp2iPQp6bklfQ/node_modules/a"
    );
    assert_eq!(
        actual.links["node_modules/a"],
        "node_modules/.store/a@1.0.0-Ik1EsnZypHyOTRCuFZ-SmQ/node_modules/a"
    );
    assert_eq!(actual.links, expected.links);
    assert_eq!(actual.packages, expected.packages);
}
