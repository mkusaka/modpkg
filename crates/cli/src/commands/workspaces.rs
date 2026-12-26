//! Workspace selection from npm/cli lib/utils/get-workspaces.js.
use globset::GlobBuilder;
use modpkg_map_workspaces::{Workspaces, map_workspaces};
use modpkg_package_json::PackageJson;
use std::path::PathBuf;

pub struct Selection {
    pub workspace_prefix: Option<PathBuf>,
    pub args: Vec<String>,
    pub targets: Vec<(Option<String>, PathBuf)>,
}

pub fn select(args: &[String]) -> Result<Selection, String> {
    let mut all = None;
    let mut include_root = false;
    let mut filters = vec![];
    let mut rest = vec![];
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--" => {
                rest.push(arg.clone());
                rest.extend(it.cloned());
                break;
            }
            "--workspaces" | "--workspaces=true" | "-ws" => all = Some(true),
            "--no-workspaces" | "--workspaces=false" => all = Some(false),
            "--include-workspace-root" | "--include-workspace-root=true" => include_root = true,
            "--no-include-workspace-root" | "--include-workspace-root=false" => {
                include_root = false
            }
            "-w" | "--workspace" => {
                filters.push(it.next().ok_or("EUSAGE: missing workspace")?.as_str())
            }
            s if s.starts_with("--workspace=") || s.starts_with("-w=") => {
                filters.push(s.split_once('=').unwrap().1)
            }
            _ => rest.push(arg.clone()),
        }
    }
    if all == Some(false) && !filters.is_empty() {
        return Err("Can not use --no-workspaces and --workspace at the same time".into());
    }
    let prefix = super::prefix::local_prefix()?;
    if all != Some(true) && filters.is_empty() {
        return Ok(Selection {
            workspace_prefix: None,
            args: rest,
            targets: vec![(None, prefix)],
        });
    }
    let mut root = prefix.clone();
    let mut pkg = PackageJson::load(&root)?.content;
    if pkg.get("workspaces").is_none() {
        for parent in prefix.ancestors().skip(1) {
            if !parent.join("package.json").is_file() {
                continue;
            }
            let candidate = PackageJson::load(parent)?.content;
            if candidate.get("workspaces").is_some() {
                root = parent.into();
                pkg = candidate;
                break;
            }
        }
    }
    let members = map_workspaces(&pkg, &root, &[]).map_err(|e| format!("{}: {}", e.code, e))?;
    if root != prefix && !members.values().any(|path| path == &prefix) {
        return Err("No workspaces found!".into());
    }
    let mut selected = Workspaces::new();
    if include_root {
        let name = pkg["name"].as_str().unwrap_or("undefined");
        selected.insert(name.into(), root.clone());
    }
    if filters.is_empty() {
        selected.extend(members);
    } else {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        for filter in &filters {
            if filter.is_empty() || filter.starts_with('-') {
                return Err("EUSAGE: missing workspace".into());
            }
            let normalized = filter
                .trim_end_matches(['/', '\\'])
                .trim_start_matches("./")
                .replace('\\', "/");
            let parent = GlobBuilder::new(&format!("{normalized}/*"))
                .literal_separator(true)
                .build()
                .ok()
                .map(|g| g.compile_matcher());
            let target = cwd.join(filter);
            for (name, path) in &members {
                let relative = path.strip_prefix(&root).unwrap_or(path);
                if name == filter
                    || path == &target
                    || path.parent() == Some(&target)
                    || relative == std::path::Path::new(filter)
                    || parent.as_ref().is_some_and(|g| g.is_match(relative))
                {
                    selected.insert(name.clone(), path.clone());
                }
            }
        }
    }
    if selected.is_empty() {
        let msg = if filters.is_empty() {
            "!".into()
        } else {
            format!(":\n  --workspace={}", filters.join(" --workspace="))
        };
        return Err(format!("No workspaces found{msg}"));
    }
    Ok(Selection {
        workspace_prefix: Some(root),
        args: rest,
        targets: selected
            .into_iter()
            .map(|(name, path)| (Some(name), path))
            .collect(),
    })
}
