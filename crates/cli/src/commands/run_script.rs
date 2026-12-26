//! Initial npm/cli run-script command port for single packages.
use modpkg_run_script::{RunOptions, run_script_pkg, script_command};
use serde_json::Value;
use std::io::Write;

pub fn run(args: &[String]) -> Result<i32, String> {
    let root = std::env::current_dir().map_err(|e| e.to_string())?;
    let pkg: Value = serde_json::from_slice(
        &std::fs::read(root.join("package.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("EJSONPARSE: {e}"))?;
    let mut ignore = false;
    let mut if_present = false;
    let mut silent = false;
    let mut pos = vec![];
    let mut it = args.iter();
    while let Some(s) = it.next() {
        match s.as_str() {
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
    let Some(event) = pos.first() else {
        if let Some(map) = pkg["scripts"].as_object() {
            for (name, cmd) in map {
                if let Some(cmd) = cmd.as_str() {
                    println!("  {name}\n    {cmd}")
                }
            }
        }
        return Ok(0);
    };
    let mut main = RunOptions::new(&root, event);
    if script_command(&main, &pkg).is_none() {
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
            RunOptions::new(&root, &format!("pre{event}")),
            main,
            RunOptions::new(&root, &format!("post{event}")),
        ]
    };
    for mut opts in events {
        opts.inherit = true;
        let Some(cmd) = script_command(&opts, &pkg) else {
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
        let result = run_script_pkg(&opts, &pkg).map_err(|e| e.to_string())?;
        if result.code != 0 {
            return Ok(result.code);
        }
    }
    Ok(0)
}
