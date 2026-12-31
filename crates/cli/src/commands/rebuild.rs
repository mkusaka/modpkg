//! Local and global rebuild command. Script decisions belong to Arborist.
use crate::utils::exit_handler::ExitHandler;
use crate::utils::resolve_allow_scripts::{Mode, policy};
use modpkg_config::{Config, Source};
use modpkg_npm_package_arg::{Kind, npa};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

fn global_settings(flags: &[String]) -> Result<(Config, PathBuf), String> {
    let mut cli = BTreeMap::from([("global".into(), "true".to_string())]);
    let mut typed = super::script_env::TypedOptions::default();
    let mut iter = flags.iter();
    while let Some(arg) = iter.next() {
        let arg = match arg.as_str() {
            "-f" => "--force",
            "-p" => "--parseable",
            "-l" => "--long",
            other => other,
        };
        let (key, value) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        let key = key
            .strip_prefix("--")
            .ok_or("EUSAGE: invalid global rebuild option")?;
        let (key, value) = match key {
            "only" | "also" | "omit" | "include" => {
                let raw = value.or_else(|| iter.next().map(String::as_str));
                typed.record(key, raw.map(str::trim));
                continue;
            }
            "no-only" | "no-also" => {
                typed.record(&key[3..], Some("null"));
                continue;
            }
            "production" | "optional" if value == Some("null") => (key, "null"),
            "no-script-shell" if value.is_none() => ("script-shell", "null"),
            "script-shell" => {
                let raw = value.or_else(|| iter.next().map(String::as_str));
                let shell = raw.ok_or("EUSAGE: missing value")?;
                (key, if shell == "false" { "null" } else { shell })
            }
            "prefix" | "allow-scripts" | "node-gyp" | "user-agent" | "userconfig"
            | "globalconfig" => (
                key,
                value
                    .or_else(|| iter.next().map(String::as_str))
                    .filter(|v| !v.is_empty())
                    .ok_or("EUSAGE: missing value")?,
            ),
            "loglevel" => {
                let level = value.or_else(|| iter.next().map(String::as_str));
                (key, level.ok_or("EUSAGE: missing loglevel")?)
            }
            "color" | "no-color" if value == Some("always") => ("color", "always"),
            "no-color"
            | "no-dev"
            | "no-production"
            | "no-optional"
            | "no-bin-links"
            | "no-json"
            | "no-long"
            | "no-parseable"
            | "no-rebuild-bundle"
            | "no-foreground-scripts"
            | "no-ignore-scripts"
            | "no-strict-npmrc"
                if matches!(value, None | Some("true" | "false")) =>
            {
                let enabled = value == Some("false");
                (&key[3..], if enabled { "true" } else { "false" })
            }
            "bin-links"
            | "dev"
            | "production"
            | "optional"
            | "color"
            | "json"
            | "long"
            | "parseable"
            | "rebuild-bundle"
            | "offline"
            | "force"
            | "ignore-scripts"
            | "foreground-scripts"
            | "strict-allow-scripts"
            | "strict-npmrc"
            | "dangerously-allow-all-scripts"
                if matches!(value, None | Some("true" | "false")) =>
            {
                (key, value.unwrap_or("true"))
            }
            _ => return Err("EUSAGE: unsupported global rebuild option".into()),
        };
        cli.insert(key.to_string(), value.to_owned());
    }
    let invalid = typed.apply(&mut cli);
    // Load with global already set, so project-local settings cannot affect a global rebuild.
    let cfg = Config::load_with_cli(Path::new("."), &cli).map_err(|e| e.to_string())?;
    crate::base_cmd::validate_cli(&cfg, &[], |message| eprintln!("mod warn {message}"))?;
    if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
        super::script_env::report_invalid(&cfg, invalid);
        super::config::report_dependency_sources(&cfg);
    }
    let prefix = Path::new(cfg.get("prefix").ok_or("Missing global prefix")?);
    let root = if cfg!(windows) {
        prefix.to_path_buf()
    } else {
        prefix.join("lib")
    };
    if !prefix.is_absolute()
        || prefix.is_symlink()
        || root.is_symlink()
        || root.join("node_modules").is_symlink()
        || cfg.interpolated("prefix")
    {
        return Err("EINVALIDLOCATION: expected a local global prefix".into());
    }
    Ok((cfg, root))
}

pub fn rebuild(args: &[String], exit: &mut ExitHandler) -> Result<(), String> {
    let global = crate::utils::cmd_list::global_requested(args);
    let selection = if global {
        None
    } else {
        Some(super::workspaces::select_implicit(args)?)
    };
    let ignored_config = selection.as_ref().and_then(|s| s.ignored_config());
    if let Some(selection) = &selection {
        selection.enter_install_root()?;
    }
    let normalized = selection.as_ref().map_or(args, |s| s.args.as_slice());
    let mut flags = Vec::new();
    let mut requests = Vec::new();
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut iter = normalized.iter().peekable();
    while let Some(arg) = iter.next() {
        if matches!(arg.as_str(), "-g" | "--global" | "--location=global") {
            continue;
        }
        if arg == "--" {
            requests.extend(iter);
            break;
        }
        if matches!(arg.as_str(), "--color" | "--no-color")
            && let Some(v) = iter.next_if(|s| matches!(s.as_str(), "true" | "false" | "always"))
        {
            flags.push(format!("{arg}={v}"));
            continue;
        }
        let level = match arg.as_str() {
            "-s" | "--silent" => Some("silent"),
            "-q" | "--quiet" => Some("warn"),
            _ => None,
        };
        if let Some(level) = level {
            flags.push(format!("--loglevel={level}"));
            continue;
        }
        if arg != "-" && arg.starts_with('-') {
            flags.push(arg.clone());
            if matches!(
                arg.as_str(),
                "--node-gyp"
                    | "--loglevel"
                    | "--user-agent"
                    | "--userconfig"
                    | "--globalconfig"
                    | "--script-shell"
                    | "--only"
                    | "--also"
                    | "--omit"
                    | "--include"
                    | "--prefix"
                    | "--allow-scripts"
            ) {
                if matches!(
                    arg.as_str(),
                    "--only"
                        | "--also"
                        | "--omit"
                        | "--include"
                        | "--userconfig"
                        | "--globalconfig"
                ) && iter.peek().is_some_and(|next| next.starts_with('-'))
                {
                    return Err("EUSAGE: missing option value".into());
                }
                flags.push(iter.next().ok_or("EUSAGE: missing option value")?.clone());
            }
            continue;
        }
        requests.push(arg);
    }
    let (cfg, root) = if global {
        global_settings(&flags)?
    } else {
        (super::ci::config(&flags)?, cwd.clone())
    };
    exit.configure_output(&cfg);
    super::workspaces::report_ignored_config(&cfg, ignored_config);
    super::script_env::report_legacy(&cfg, &flags);
    crate::base_cmd::warn_force(&cfg);
    super::run_script::engines::check_project_developer(&cfg)?;
    // Rebuild.exec validates every positional filter before selecting
    // nodes. A rejected filter must never become a full-tree rebuild.
    // rebuild.js roots Arborist at npm.prefix but calls npa(arg) in the
    // original invocation directory, including when --prefix was explicit.
    let base = crate::utils::cmd_list::invocation_directory().unwrap_or(&cwd);
    let mut specs = Vec::with_capacity(requests.len());
    for arg in requests {
        let spec = npa(arg, base).map_err(super::install::argument_error)?;
        if !matches!(spec.kind, Kind::Version | Kind::Range | Kind::Directory)
            && spec.raw_spec != "*"
        {
            return Err("`mod rebuild` only supports SemVer version/range specifiers".into());
        }
        specs.push(spec);
    }
    let mut names = Vec::new();
    let mut include_root = false;
    let mut filtered = false;
    if let Some(selection) = selection {
        let selection = selection
            .configured_targets(args, &cfg)?
            .unwrap_or(selection);
        if let Some(prefix) = selection.workspace_prefix {
            filtered = true;
            for (name, path) in selection.targets {
                if path == prefix {
                    include_root = true;
                } else if let Some(name) = name {
                    names.push(name);
                }
            }
        } else {
            filtered = !super::workspaces::configured(args, &cfg, false)?;
        }
    }
    let arb = if global {
        let policy = policy(&cfg, &root, Mode::Global)?;
        let explicit = cfg.source("dangerously-allow-all-scripts") == Some(Source::Cli)
            && cfg.get("dangerously-allow-all-scripts") == Some("true");
        let custom = cfg
            .source("user-agent")
            .is_some_and(|s| s != Source::Default);
        let env = if custom && cfg.get("ignore-scripts") != Some("true") {
            super::script_env::script_env_for_selection(&cfg, &root, "rebuild", false)
        } else {
            super::script_env::script_env(&cfg, &root, "rebuild")
        };
        modpkg_arborist::Arborist::new(&root)
            .with_allow_all_scripts(explicit)
            .with_global_scripts()
            .with_rebuild_bundle(cfg.get("rebuild-bundle") != Some("false"))
            .with_script_policy(policy)
            .with_script_options(
                env,
                cfg.script_shell().map(Into::into),
                cfg.get("foreground-scripts") == Some("true"),
            )
    } else {
        let workspace = !names.is_empty();
        super::ci::script_arborist_for_selection(&cfg, "rebuild", None, workspace)?
    };
    let options = super::ci::options(&cfg, false);
    let selected = |node: &modpkg_arborist::Node, bundled: bool| {
        specs.is_empty()
            || !bundled
                && specs.iter().any(|spec| {
                    if spec.kind == Kind::Directory {
                        return spec
                            .fetch_spec
                            .as_deref()
                            .is_some_and(|path| Path::new(path) == root.join(&node.location));
                    }
                    spec.name.as_deref() == Some(&node.name)
                        && (matches!(spec.raw_spec.as_str(), "" | "*")
                            || node.version.as_deref().is_some_and(|version| {
                                modpkg_node_semver::satisfies(version, &spec.raw_spec)
                            }))
                })
    };
    let report = if global {
        let force = cfg.source("force") == Some(Source::Cli) && cfg.get("force") == Some("true");
        arb.rebuild_global_filtered_with_force(options, force, selected)
    } else if specs.is_empty() && filtered {
        let members: Vec<_> = names.iter().map(String::as_str).collect();
        arb.rebuild_workspaces(options, &members, include_root)
    } else {
        arb.rebuild_filtered(options, selected)
    }
    .map_err(|e| e.to_string())?;
    if !report.unreviewed.is_empty() && !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
        let count = report.unreviewed.len();
        let noun = if count == 1 { "package" } else { "packages" };
        let advice = if global {
            let names = report
                .unreviewed
                .iter()
                .filter_map(|loc| loc.rsplit("node_modules/").next())
                .filter(|name| {
                    modpkg_validate_npm_package_name::validate(name).valid_for_new_packages
                        && name
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"@/-_.".contains(&c))
                })
                .collect::<std::collections::BTreeSet<_>>();
            if names.is_empty() {
                "Review global allow-scripts settings.".into()
            } else {
                format!(
                    "Run `mod config set allow-scripts={}` to allow their scripts.",
                    names.into_iter().collect::<Vec<_>>().join(",")
                )
            }
        } else {
            "Run `mod install-scripts ls` to review.".into()
        };
        use std::io::IsTerminal;
        let color = cfg.color_for_tty(std::io::stderr().is_terminal());
        let prefix = modpkg_cli::display::log_prefix("mod", "warn", "rebuild", color);
        eprintln!(
            "{prefix} {count} {noun} had install scripts blocked because they are not covered by allowScripts. {advice}"
        );
    }
    println!("rebuilt dependencies successfully");
    Ok(())
}

// npm/cli 7acc3775 test/lib/commands/rebuild.js "global prefix" and
// workspaces/config/lib/definitions/definitions.js buildOmitList.
#[test]
fn global_rebuild_retains_each_valid_dependency_choice() {
    let prefix = tempfile::tempdir().unwrap();
    let flags = [
        "--prefix",
        prefix.path().to_str().unwrap(),
        "--omit=dev",
        "--omit",
        "invalid",
        "--omit=optional",
        "--include=dev",
        "--include",
        "peer",
    ]
    .map(String::from);
    let (cfg, _) = global_settings(&flags).unwrap();
    assert_eq!(cfg.get_all_at(Source::Cli, "omit"), ["dev", "optional"]);
    assert_eq!(cfg.get_all_at(Source::Cli, "include"), ["dev", "peer"]);
}
