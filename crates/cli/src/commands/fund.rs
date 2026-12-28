//! npm/cli lib/commands/fund.js.
use crate::utils::open_url;
use modpkg_arborist::Arborist;
use modpkg_libnpmfund::{is_valid_funding, normalize_funding, read_tree_with_options};
use modpkg_node_semver::SemVer;
use modpkg_npm_package_arg::npa;
use serde_json::{Value, json};

mod display;

fn sources(funding: &Value) -> Vec<&Value> {
    funding
        .as_array()
        .map_or(std::slice::from_ref(funding), Vec::as_slice)
        .iter()
        .filter(|v| is_valid_funding(v) && !v.is_array())
        .collect()
}
fn printable(name: &str, pkg: &Value) -> String {
    let version = pkg["version"]
        .as_str()
        .map(|v| format!("@{v}"))
        .unwrap_or_default();
    format!("{name}{version}").escape_default().to_string()
}
pub fn fund(args: &[String], json: bool) -> Result<(), String> {
    let selection = super::workspaces::select_implicit(args)?;
    let (cfg, fields) = super::config::parse_options(&selection.args)?;
    let scope = if fields.is_empty() {
        selection.inspection_scope(args, &cfg)?
    } else {
        selection.configured_scope(args, &cfg)?
    };
    if cfg.get("global") == Some("true") || cfg.get("location") == Some("global") {
        return Err("EFUNDGLOBAL: `npm fund` does not support global packages".into());
    }
    let which = cfg
        .get("which")
        .map(|v| {
            v.parse::<usize>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or("EFUNDNUMBER: `npm fund [<package-spec>] --which=fundingSourceNumber` must be given a positive integer")
        })
        .transpose()?;
    let root = selection
        .workspace_prefix
        .unwrap_or(super::prefix::local_prefix()?);
    let tree = Arborist::new(&root)
        .load_actual()
        .map_err(|e| e.to_string())?;
    if let [spec] = fields.as_slice() {
        let selected = scope.dependencies(&tree);
        let arg = npa(spec, &root).map_err(|e| e.to_string())?;
        let local = arg
            .name
            .as_deref()
            .and_then(|name| {
                tree.inventory
                    .query("name", Some(name))
                    .filter(|node| {
                        selected.as_ref().is_none_or(|set| {
                            set.contains(node.target.as_deref().unwrap_or(&node.location))
                        })
                    })
                    .filter_map(|node| Some((SemVer::parse(node.version.as_deref()?).ok()?, node)))
                    .max_by(|a, b| a.0.cmp(&b.0))
            })
            .map(|(_, node)| node.package.clone());
        let pkg = match local {
            Some(pkg) => pkg,
            None => super::repo::metadata(&cfg, spec).unwrap_or_default(),
        };
        let funding = normalize_funding(&pkg["funding"]);
        let sources = sources(&funding);
        if sources.is_empty() {
            return Err(format!(
                "ENOFUND: No valid funding method available for: {spec}"
            ));
        }
        let selected = which
            .or((sources.len() == 1).then_some(1))
            .filter(|n| *n <= sources.len());
        // npm writes ambiguous choices to standard output even in JSON
        // mode. Only a single selected URL goes through open-url's buffer.
        if selected.is_none()
            && let Some(index) = which
        {
            println!("--which={index} is not a valid index");
        }
        for (index, source) in sources.iter().enumerate() {
            if selected.is_some_and(|i| i != index + 1) {
                continue;
            }
            let prefix = source["type"]
                .as_str()
                .filter(|t| !t.is_empty())
                .map(|t| format!("{} funding", t.escape_default()))
                .unwrap_or_else(|| "Funding".into());
            let title = format!("{prefix} available at the following URL");
            let url = source["url"].as_str().unwrap();
            if selected.is_none() {
                println!("{}: {title}: {url}", index + 1);
                continue;
            }
            if let Some(url) = open_url::open(&cfg, url, false)? {
                if json {
                    let result = json!({"title": title, "url": url});
                    println!("{}", serde_json::to_string_pretty(&result).unwrap());
                } else {
                    println!("{title}:\n{url}");
                }
            }
            return Ok(());
        }
        println!(
            "Run `npm fund [<package-spec>] --which=1`, for example, to open the first funding URL listed in that package"
        );
        return Ok(());
    }
    if !fields.is_empty() {
        return Err("EUSAGE: mod fund [package]".into());
    }
    // npm's summary only applies a nonempty workspaceNames filter.
    let selected = scope.member_dependencies(&tree);
    let info = read_tree_with_options(&tree, root.to_str(), false, selected.as_ref())?;
    if json {
        println!("{}", serde_json::to_string_pretty(&info).unwrap());
    } else {
        print!(
            "{}",
            display::human(
                &info,
                cfg.get("unicode") == Some("true"),
                matches!(cfg.get("color"), Some("true" | "always"))
            )
        );
    }
    Ok(())
}
