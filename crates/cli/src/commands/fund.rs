//! npm/cli lib/commands/fund.js.
use crate::utils::exit_handler::ExitHandler;
use crate::utils::open_url;
use modpkg_arborist::Arborist;
use modpkg_libnpmfund::{is_valid_funding, normalize_funding, read_tree_with_options};
use modpkg_node_semver::SemVer;
use modpkg_npm_package_arg::{Kind, npa};
use serde_json::{Value, json};
use std::io::IsTerminal;
use std::path::Path;

mod display;

fn sources(funding: &Value) -> Vec<&Value> {
    funding
        .as_array()
        .map_or(std::slice::from_ref(funding), Vec::as_slice)
        .iter()
        .filter(|v| is_valid_funding(v) && !v.is_array())
        .collect()
}
// libnpmfund omits falsy versions, but preserves the JSON type of
// truthy ones. Only fund.js getPrintableName interpolates that value.
fn printable(name: &str, pkg: &Value) -> Result<String, String> {
    let mut title = name.to_owned();
    if let Some(version) = pkg.get("version") {
        title.push('@');
        title.push_str(&modpkg_package_json::field_label(version)?);
    }
    Ok(title.escape_debug().to_string())
}
// npm converts the validated Number to a string before parseInt(..., 10).
// At the ECMAScript exponential thresholds only the leading digit remains.
// Plain decimal representations can contain up to 21 integer digits.
fn source_number(raw: &str) -> Option<u128> {
    let number = modpkg_config::typed_field::number(raw)?.as_f64()?;
    ryu_js::Buffer::new()
        .format_finite(number)
        .split(['.', 'e'])
        .next()?
        .parse::<u128>()
        .ok()
        .filter(|n| *n != 0)
}

pub fn fund(args: &[String], exit: &mut ExitHandler) -> Result<(), String> {
    let package_args = super::workspaces::package_args(args)?;
    let (cfg, fields) = super::config::parse_project_options(
        &package_args,
        super::workspaces::explicit_switch(args),
        None,
        None,
    )?;
    exit.configure_output(&cfg);
    let json = exit.json;
    super::config::log_discovery(&cfg);
    crate::base_cmd::warn_force(&cfg);
    super::run_script::engines::check_project_developer(&cfg)?;
    let selection = super::workspaces::select_for_package(args, &cfg)?;
    let which = cfg.get("which")
        .filter(|v| !matches!(*v, "null" | "false"))
        .map(|v| {
            source_number(v)
                .ok_or("EFUNDNUMBER: `npm fund [<package-spec>] --which=fundingSourceNumber` must be given a positive integer")
        })
        .transpose()?;
    if cfg.get("global") == Some("true") || cfg.get("location") == Some("global") {
        return Err("EFUNDGLOBAL: `npm fund` does not support global packages".into());
    }
    let root = cfg
        .path(modpkg_config::Source::Project)
        .and_then(Path::parent)
        .ok_or("Missing project configuration path")?;
    let tree = Arborist::new(root)
        .with_legacy_peer_deps(cfg.get("legacy-peer-deps") == Some("true"))
        .load_actual()
        .map_err(|e| e.to_string())?;
    if let Some(spec) = fields.first().filter(|spec| !spec.is_empty()) {
        // openFundingUrl searches the complete installed inventory. Only
        // the funding summary below is filtered by workspace membership.
        let arg = npa(spec, root).map_err(super::install::argument_error)?;
        let node = if arg.kind == Kind::Directory {
            arg.fetch_spec.as_deref().and_then(|path| {
                tree.inventory.iter().find_map(|(location, node)| {
                    (super::prefix::node_path(root, location) == Path::new(path)).then_some(node)
                })
            })
        } else {
            arg.name.as_deref().and_then(|name| {
                tree.inventory
                    .query("name", Some(name))
                    .filter_map(|node| Some((SemVer::parse(node.version.as_deref()?).ok()?, node)))
                    // Stable sort(semver.rcompare) selects the first inventory
                    // entry on ties. Iterator::max_by would return the last.
                    .min_by(|a, b| b.0.cmp(&a.0))
                    .map(|(_, node)| node)
            })
        };
        let local = node.map(|node| {
            node.target
                .as_deref()
                .and_then(|target| tree.inventory.get(target))
                .unwrap_or(node)
                .package
                .clone()
        });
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
            .and_then(|n| usize::try_from(n).ok())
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
            // fund.js urlMessage interpolates any truthy type. Preserve
            // printable Unicode while still escaping terminal controls.
            let typed = match &source["type"] {
                Value::Null | Value::Bool(false) => false,
                Value::Number(n) => n.as_f64() != Some(0.0),
                Value::String(text) => !text.is_empty(),
                _ => true,
            };
            let prefix = if typed {
                let label = modpkg_package_json::field_label(&source["type"])?;
                if json && selected.is_some() {
                    // open-url.js buffers the unescaped title. Let JSON
                    // encode quotes and control characters exactly once.
                    format!("{label} funding")
                } else {
                    format!("{} funding", label.escape_debug())
                }
            } else {
                "Funding".into()
            };
            let title = format!("{prefix} available at the following URL");
            let url = source["url"].as_str().unwrap();
            if selected.is_none() {
                println!("{}: {title}: {url}", index + 1);
                continue;
            }
            if let Some(url) = open_url::open(&cfg, url, false)? {
                if json {
                    let result = json!({"title": title, "url": url});
                    print_json(&result)?;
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
    // npm's summary only applies a nonempty workspaceNames filter.
    let selected = selection
        .map(|s| s.configured_scope(args, &cfg))
        .transpose()?
        .and_then(|scope| scope.member_dependencies(&tree));
    let info = read_tree_with_options(&tree, root.to_str(), false, selected.as_ref())?;
    if json {
        print_json(&info)?;
    } else {
        let color = cfg.color_for_tty(std::io::stdout().is_terminal());
        println!("{}", display::human(&info, cfg.unicode(), color)?);
    }
    Ok(())
}

fn print_json(value: &Value) -> Result<(), String> {
    let text = modpkg_cli::display::pretty_json(value).map_err(|e| e.to_string())?;
    println!("{}", crate::utils::error_message::terminal_json(&text));
    Ok(())
}
