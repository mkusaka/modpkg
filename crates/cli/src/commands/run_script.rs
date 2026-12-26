//! npm/cli lib/commands/run.js for single packages and workspaces.
use modpkg_run_script::{RunOptions, run_script_pkg, script_command};
use serde_json::Value;
use std::io::Write;

pub fn run(args: &[String]) -> Result<i32, String> {
    let selection = super::workspaces::select(args)?;
    let args = &selection.args;
    let mut json = false;
    let mut parseable = false;
    let mut ignore = false;
    let mut if_present = false;
    let mut silent = false;
    let mut pos = vec![];
    let mut it = args.iter();
    while let Some(s) = it.next() {
        match s.as_str() {
            "--json" => json = true,
            "--parseable" => parseable = true,
            "--ignore-scripts" => ignore = true,
            "--if-present" => if_present = true,
            "--silent" | "-s" => silent = true,
            "--" => {
                pos.extend(it.cloned());
                break;
            }
            s if s.starts_with('-') => return Err(format!("EUSAGE: unsupported run option {s}")),
            _ => pos.push(s.clone()),
        }
    }
    let mut aggregate = serde_json::json!({});
    let mut exit = 0;
    for (workspace, root) in selection.targets {
        let pkg = modpkg_package_json::PackageJson::load(&root)?.content;
        if pos.is_empty() {
            if silent {
                continue;
            }
            let scripts = pkg["scripts"].as_object().cloned().unwrap_or_default();
            if json {
                if let Some(name) = workspace {
                    aggregate[name] = scripts.into()
                } else {
                    aggregate = scripts.into()
                }
                continue;
            }
            if scripts.is_empty() {
                continue;
            }
            if let Some(name) = &workspace
                && !parseable
            {
                println!("Scripts available in {name}:");
            }
            for (name, cmd) in scripts {
                if let Some(cmd) = cmd.as_str() {
                    if parseable {
                        let prefix = workspace
                            .as_ref()
                            .map(|s| format!("{s}:"))
                            .unwrap_or_default();
                        println!("{prefix}{name}:{cmd}")
                    } else {
                        println!("  {name}\n    {cmd}")
                    }
                }
            }
            continue;
        }
        let outcome = run_at(&root, &pkg, &pos, ignore, if_present, silent);
        if let Some(name) = workspace {
            match outcome {
                Ok(0) => (),
                failure => {
                    let (code, detail) = match failure {
                        Ok(code) => (code, format!("code {code}")),
                        Err(e) => (1, e),
                    };
                    eprintln!(
                        "mod error Lifecycle script \"{}\" failed: {detail}\nworkspace {name}\nlocation {}",
                        pos[0],
                        root.display()
                    );
                    exit = code;
                }
            }
        } else {
            return outcome;
        }
    }
    if json && pos.is_empty() && !silent {
        println!("{aggregate:#}")
    }
    Ok(exit)
}

fn run_at(
    root: &std::path::Path,
    pkg: &Value,
    pos: &[String],
    ignore: bool,
    if_present: bool,
    silent: bool,
) -> Result<i32, String> {
    let event = &pos[0];
    let mut main = RunOptions::new(root, event);
    if script_command(&main, pkg).is_none() {
        if event == "start" && root.join("server.js").is_file() {
            main.cmd = Some("node server.js".into())
        } else if if_present {
            return Ok(0);
        } else {
            return Err(format!("Missing script: \"{event}\""));
        }
    }
    main.args = pos[1..].to_vec();
    let events = if ignore {
        vec![main]
    } else {
        vec![
            RunOptions::new(root, &format!("pre{event}")),
            main,
            RunOptions::new(root, &format!("post{event}")),
        ]
    };
    for mut opts in events {
        opts.inherit = true;
        let Some(cmd) = script_command(&opts, pkg) else {
            continue;
        };
        if !silent {
            println!(
                "\n> {}@{} {}\n> {}\n",
                pkg["name"].as_str().unwrap_or_default(),
                pkg["version"].as_str().unwrap_or_default(),
                opts.event,
                cmd
            );
            std::io::stdout().flush().map_err(|e| e.to_string())?;
        }
        let result = run_script_pkg(&opts, pkg).map_err(|e| e.to_string())?;
        if result.code != 0 {
            return Ok(result.code);
        }
    }
    Ok(0)
}
