//! npm/cli lib/utils/installed-{deep,shallow}.js.
use super::super::ls::inspection_number;
use modpkg_arborist::Arborist;
use std::{
    collections::HashSet,
    env,
    path::{Path, PathBuf},
};

fn deep(root: &Path, global: bool, depth: f64) -> Vec<String> {
    let Ok(tree) = Arborist::new(root).load_actual() else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for (location, node) in tree.inventory.iter() {
        if location.is_empty() || !super::safe_candidate(&node.name) {
            continue;
        }
        let level = location.matches("node_modules/").count();
        // Global top-level packages are project roots in npm's global
        // inventory, so depth zero also includes their direct children.
        let offset = if global { 2.0 } else { 1.0 };
        if level as f64 - offset <= depth {
            rows.push((level, node.name.as_str()));
        }
    }
    rows.sort_by_cached_key(|(level, name)| (*level, name.to_ascii_lowercase()));
    let mut seen = HashSet::new();
    rows.into_iter()
        .filter(|(_, name)| seen.insert(*name))
        .map(|(_, name)| name.to_owned())
        .collect()
}

fn names(
    local: &Path,
    global: Option<&Path>,
    global_only: bool,
    depth: Option<f64>,
    remain: usize,
) -> Result<Option<Vec<String>>, String> {
    if depth.is_none() && remain > 3 {
        return Ok(None);
    }
    let read = |root: &Path, global| match depth {
        Some(limit) => Ok(deep(root, global, limit)),
        None => super::super::global::installed_names(&root.join("node_modules"), false),
    };
    let mut output = Vec::new();
    if let Some(root) = global {
        for mut name in read(root, true)? {
            if !super::safe_candidate(&name) {
                continue;
            }
            if !global_only {
                name.push_str(" -g");
            }
            output.push(name);
        }
    }
    if !global_only {
        let locals = read(local, false)?;
        output.extend(locals.into_iter().filter(|s| super::safe_candidate(s)));
    }
    Ok(Some(output))
}

pub(super) fn complete(previous: &[String], prefix: &str) -> Result<bool, String> {
    let mut command = None;
    let mut global = false;
    let mut depth = None;
    // Do not scan an arbitrary global prefix selected by a project's .npmrc.
    let mut base = env::var_os("npm_config_prefix")
        .or_else(|| env::var_os("NPM_CONFIG_PREFIX"))
        .or_else(|| env::var_os("PREFIX"))
        .map(PathBuf::from);
    let mut args = previous[1..].iter().peekable();
    let mut remain = 2;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--global" | "--no-global" | "-g" => {
                let enabled = args
                    .next_if(|s| matches!(s.as_str(), "true" | "false"))
                    .is_none_or(|s| s == "true");
                global = enabled != (arg == "--no-global");
            }
            "--global=true" | "--no-global=false" | "-g=true" => global = true,
            "--global=false" | "--no-global=true" | "-g=false" => global = false,
            "--prefix" => base = args.next().map(PathBuf::from),
            "--depth" => depth = Some(args.next().map_or("1", String::as_str)),
            s if s.starts_with("--prefix=") => base = Some(s[9..].into()),
            s if s.starts_with("--depth=") => depth = Some(&s[8..]),
            _ if command.is_none() => command = Some(arg.as_str()),
            _ => remain += 1,
        }
    }
    let deep = match command.and_then(crate::utils::cmd_list::deref) {
        Some("update" | "ls" | "fund" | "explain" | "rebuild") => true,
        Some("uninstall" | "edit" | "explore") => false,
        _ => return Ok(false),
    };
    let local = super::super::prefix::local_prefix()?;
    // Local completion also offers global packages with a -g suffix.
    // Honor the user's configured prefix even without an environment override.
    let mut limit = depth.and_then(inspection_number);
    if base.is_none() || (deep && depth.is_none()) {
        let cfg = modpkg_config::Config::load(&local).map_err(|e| e.to_string())?;
        if deep && depth.is_none() {
            limit = cfg.get("depth").and_then(inspection_number);
        }
        if base.is_none() && cfg.source("prefix") != Some(modpkg_config::Source::Project) {
            base = cfg.get("prefix").map(PathBuf::from);
        }
    }
    let mut base = base.filter(|p| p.is_absolute());
    if let Some(path) = base.as_mut().filter(|_| !cfg!(windows)) {
        path.push("lib");
    }
    let root = base.as_deref().filter(|p| global || *p != local);
    let depth = deep.then_some(limit.unwrap_or(f64::INFINITY));
    let shell = env::var_os("COMP_LINE").is_some() && env::var_os("COMP_POINT").is_some();
    // completion.js isFlag finds no command-specific definition for these options.
    if shell && !deep && previous.last().is_some_and(|arg| arg.starts_with('-')) {
        return Ok(true);
    }
    if let Some(mut list) = names(&local, root, global, depth, remain)? {
        // installed-shallow.js emits locals first. completion.js wrap filters
        // that sequence without sorting it, unlike the direct index interface.
        if shell && !deep {
            list.sort_by_key(|name| name.ends_with(" -g"));
        } else {
            list.sort();
        }
        for name in list {
            if name.starts_with(prefix) {
                println!("{name}");
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::fs;

    fn write(dir: &Path, name: &str, version: &str, dependencies: Value) {
        fs::create_dir_all(dir).unwrap();
        let pkg = json!({"name":name,"version":version,"dependencies":dependencies});
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }

    fn inventory(global_only: bool, depth: f64) -> Vec<String> {
        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().join("local");
        let global = tmp.path().join("global");
        let modules = local.join("node_modules");
        fs::create_dir_all(&modules).unwrap();
        let root = json!({
            "name":"test-installed-deep","version":"1.0.0",
            "dependencies":{"a":"^1.0.0","b":"^1.0.0","c":"^1.0.0"},
            "devDependencies":{"d":"^1.0.0"},"peerDependencies":{"e":"^1.0.0"}
        });
        fs::write(local.join("package.json"), root.to_string()).unwrap();
        for (name, deps) in [
            ("a", json!({"f":"^1.0.0"})),
            ("b", json!({})),
            ("c", json!({"ch":"1.0.0"})),
            ("ch", json!({})),
            ("d", json!({})),
            ("e", json!({})),
            ("f", json!({"g":"^1.0.0","e":"^2.0.0"})),
            ("g", json!({})),
        ] {
            write(&modules.join(name), name, "1.0.0", deps);
        }
        let e = modules.join("f/node_modules/e");
        write(&e, "e", "2.0.0", json!({"bb":"^1.0.0"}));
        write(&e.join("node_modules/bb"), "bb", "1.0.0", json!({}));
        let modules = global.join("node_modules");
        write(&modules.join("foo"), "foo", "1.0.0", json!({}));
        let bar = modules.join("bar");
        write(&bar, "bar", "1.0.0", json!({"a-bar":"^1.0.0"}));
        let nested = bar.join("node_modules/a-bar");
        write(&nested, "a-bar", "1.0.0", json!({}));
        names(&local, Some(&global), global_only, Some(depth), 2)
            .unwrap()
            .unwrap()
    }

    #[test]
    fn deep_combined() {
        let expected = [
            "bar -g", "foo -g", "a-bar -g", "a", "b", "c", "ch", "d", "e", "f", "g", "bb",
        ];
        assert_eq!(inventory(false, f64::INFINITY), expected);
    }

    #[test]
    fn deep_global() {
        assert_eq!(inventory(true, f64::INFINITY), ["bar", "foo", "a-bar"]);
    }

    #[test]
    fn deep_limit() {
        let expected = [
            "bar -g", "foo -g", "a-bar -g", "a", "b", "c", "ch", "d", "e", "f", "g",
        ];
        assert_eq!(inventory(false, 0.0), expected);
    }

    #[test]
    fn deep_global_limit() {
        assert_eq!(inventory(true, 0.0), ["bar", "foo", "a-bar"]);
    }

    fn shallow(global_only: bool, remain: usize) -> Option<Vec<String>> {
        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().join("local");
        let global = tmp.path().join("global");
        for (base, a, b) in [(&local, "a", "@scope/b"), (&global, "x", "@scope/y")] {
            let modules = base.join("node_modules");
            fs::create_dir_all(modules.join(a)).unwrap();
            fs::create_dir_all(modules.join(b)).unwrap();
        }
        let mut result = names(&local, Some(&global), global_only, None, remain).unwrap()?;
        result.sort();
        Some(result)
    }

    #[test]
    fn shallow_combined() {
        let expected = ["@scope/b", "@scope/y -g", "a", "x -g"];
        assert_eq!(shallow(false, 0).unwrap(), expected);
    }

    #[test]
    fn shallow_global() {
        assert_eq!(shallow(true, 0).unwrap(), ["@scope/y", "x"]);
    }

    #[test]
    fn shallow_skips_extra_words() {
        assert_eq!(shallow(false, 6), None);
    }
}
