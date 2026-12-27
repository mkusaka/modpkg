//! Port of npm diff's retrieveSpecs, convertVersionsToSpecs and findVersionsByPackageName.
use modpkg_arborist::{Arborist, Node, Tree};
use modpkg_node_semver::valid_range;
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use std::path::Path;
const PROJECT: &str = "EUSAGE: Needs multiple arguments to compare or run from a project dir.";
const TWO_VERSIONS: &str =
    "EUSAGE: Needs to be run from a project dir in order to diff two versions.";

fn project_name(root: &Path, message: &str) -> Result<String, String> {
    let pkg = PackageJson::load(root).map_err(|_| message)?;
    pkg.content["name"]
        .as_str()
        .filter(|s| modpkg_validate_npm_package_name::validate(s).valid_for_old_packages)
        .map(str::to_owned)
        .ok_or_else(|| message.into())
}
fn installed<'a>(tree: &'a Tree, name: &str) -> Option<&'a Node> {
    tree.inventory
        .query("name", Some(name))
        .find(|node| !node.location.is_empty() && node.version.is_some())
}
fn installed_source(root: &Path, node: &Node) -> Result<String, String> {
    let location = node.target.as_deref().unwrap_or(&node.location);
    let path = root
        .join(location)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !path.starts_with(root.canonicalize().map_err(|e| e.to_string())?) {
        return Err("EDIFF: installed package outside comparison root".into());
    }
    Ok(format!("file:./{location}"))
}
// Never turn untrusted manifest fields into a local path or a remote URL.
fn registry(name: &str, request: &str, root: &Path) -> Result<String, String> {
    let spec =
        modpkg_npm_package_arg::resolve(Some(name), request, root).map_err(|e| e.to_string())?;
    if !matches!(spec.kind, Kind::Version | Kind::Tag | Kind::Range) {
        return Err("EUSAGE: expected registry version, tag or range".into());
    }
    Ok(format!("{name}@{request}"))
}
fn pair(a: &str, b: &str, root: &Path) -> Result<[String; 2], String> {
    let versions = [valid_range(a).is_some(), valid_range(b).is_some()];
    let mut pair = [a.to_owned(), b.to_owned()];
    if versions == [true, true] {
        let name = project_name(root, TWO_VERSIONS)?;
        return Ok([registry(&name, a, root)?, registry(&name, b, root)?]);
    }
    let mut actual = None;
    for (i, raw) in [a, b].into_iter().enumerate() {
        if versions[i] {
            continue;
        }
        let spec = npa(raw, root).map_err(|e| e.to_string())?;
        if versions[1 - i] {
            let name = spec.name.as_deref().ok_or(PROJECT)?;
            pair[1 - i] = registry(name, &pair[1 - i], root)?;
        }
        if spec.raw_spec == "*"
            && let Some(name) = spec.name.as_deref()
            && let Some(tree) = actual.get_or_insert_with(|| Arborist::new(root).load_actual().ok())
            && let Some(node) = installed(tree, name)
        {
            pair[i] = installed_source(root, node)?;
        }
    }
    Ok(pair)
}

pub(super) fn retrieve(args: &[String], root: &Path, tag: &str) -> Result<[String; 2], String> {
    let cwd = ".".to_owned();
    let arg = match args {
        [] => return Ok([registry(&project_name(root, PROJECT)?, tag, root)?, cwd]),
        [a, b] => return pair(a, b, root),
        [a] => a,
        _ => return Err("EUSAGE: Can't use more than two --diff arguments.".into()),
    };
    if valid_range(arg).is_some() {
        return Ok([registry(&project_name(root, PROJECT)?, arg, root)?, cwd]);
    }
    let spec = npa(arg, root).map_err(|e| e.to_string())?;
    match spec.kind {
        Kind::Directory | Kind::File => return Ok([arg.to_owned(), cwd]),
        Kind::Remote | Kind::Git => {
            return Err(format!(
                "EUSAGE: Spec type {} not supported.",
                if spec.kind == Kind::Git {
                    "git"
                } else {
                    "remote"
                }
            ));
        }
        _ => {}
    }
    let name = spec.name.as_deref().ok_or(PROJECT)?;
    if let Ok(tree) = Arborist::new(root).load_actual()
        && let Some(node) = installed(&tree, name)
    {
        let source = installed_source(root, node)?;
        if spec.raw_spec != "*" {
            return Ok([source, arg.to_owned()]);
        }
        let wanted = tree
            .root()
            .and_then(|root| root.edges_out.get(name))
            .or_else(|| {
                node.edges_in
                    .iter()
                    .find_map(|(parent, key)| tree.inventory.get(parent)?.edges_out.get(key))
            })
            .map_or("*", |edge| edge.spec.as_str());
        // The registry fetcher picks the wanted version from this same document.
        return Ok([source, registry(name, wanted, root)?]);
    }
    PackageJson::load(root).map_err(|_| PROJECT)?;
    Ok([arg.to_owned(), cwd])
}
