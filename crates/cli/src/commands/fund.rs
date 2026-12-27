//! npm/cli lib/commands/fund.js.
use modpkg_arborist::Arborist;
use modpkg_config::{Config, Source};
use modpkg_libnpmfund::{is_valid_funding, normalize_funding, read_tree_with_options};
use modpkg_node_semver::SemVer;
use modpkg_npm_package_arg::npa;
use serde_json::{Value, json};
use std::{path::Path, process::Command};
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
// Never execute a browser configured by the checked-out project. Pass the
// validated URL as a single argument without interpreting a shell command.
pub(super) fn open(cfg: &Config, url: &str) -> Result<bool, String> {
    if cfg.get("no-browser") == Some("true")
        || !matches!(
            cfg.source("browser"),
            Some(Source::Cli | Source::Environment)
        )
    {
        return Ok(false);
    }
    let Some(browser) = cfg
        .get("browser")
        .filter(|v| !matches!(*v, "false" | "true" | ""))
    else {
        return Ok(false);
    };
    if !Path::new(browser).is_absolute() {
        return Err("EUSAGE: --browser requires an absolute executable path".into());
    }
    #[cfg(windows)]
    if !Path::new(browser)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err("EUSAGE: --browser requires a Windows executable".into());
    }
    match Command::new(browser).arg(url).status() {
        Ok(s) if s.success() => Ok(true),
        Ok(s) if s.code() == Some(127) => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
        Ok(s) => Err(format!("Failed to open browser ({s})")),
    }
}
pub fn fund(args: &[String], json: bool) -> Result<(), String> {
    let selection = super::workspaces::select_implicit(args)?;
    let scope = selection.scope(args);
    let (cfg, fields) = super::config::parse_options(&selection.args)?;
    if cfg.get("global") == Some("true") {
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
    let selected = scope.dependencies(&tree);
    if let [spec] = fields.as_slice() {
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
        if selected.is_none()
            && let Some(index) = which
            && !json
        {
            println!("--which={index} is not a valid index");
        }
        let mut results = vec![];
        for (index, source) in sources.iter().enumerate() {
            if selected.is_some_and(|i| i != index + 1) {
                continue;
            }
            let prefix = source["type"]
                .as_str()
                .map(|t| format!("{} funding", t.escape_default()))
                .unwrap_or_else(|| "Funding".into());
            let title = format!("{prefix} available at the following URL");
            let url = source["url"].as_str().unwrap();
            if selected.is_some() && open(&cfg, url)? {
                return Ok(());
            }
            if json {
                results.push(json!({"title":title,"url":url}));
            } else if selected.is_some() {
                println!("{title}:\n{url}");
            } else {
                println!("{}: {title}: {url}", index + 1);
            }
        }
        if selected.is_none() && !json {
            println!(
                "Run `npm fund [<package-spec>] --which=1`, for example, to open the first funding URL listed in that package"
            );
        }
        if json {
            println!(
                "{}",
                if selected.is_some() {
                    results.remove(0)
                } else {
                    Value::Array(results)
                }
            );
        }
        return Ok(());
    }
    if !fields.is_empty() {
        return Err("EUSAGE: mod fund [package]".into());
    }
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
