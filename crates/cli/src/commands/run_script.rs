//! npm/cli lib/commands/run.js for single packages and workspaces.
use modpkg_run_script::{RunOptions, run_script_pkg, script_command};
use serde_json::Value;
use std::{
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Default)]
struct Flags {
    ignore: bool,
    if_present: bool,
    silent: bool,
    shell: Option<PathBuf>,
}

fn list(pkg: &Value, scripts: &serde_json::Map<String, Value>) {
    let lifecycle = [
        "prepare",
        "prepublishOnly",
        "prepack",
        "postpack",
        "dependencies",
        "preinstall",
        "install",
        "postinstall",
        "prepublish",
        "publish",
        "postpublish",
        "prerestart",
        "restart",
        "postrestart",
        "prestart",
        "start",
        "poststart",
        "prestop",
        "stop",
        "poststop",
        "pretest",
        "test",
        "posttest",
        "preuninstall",
        "uninstall",
        "postuninstall",
        "preversion",
        "version",
        "postversion",
    ];
    let id = pkg["_id"]
        .as_str()
        .or_else(|| pkg["name"].as_str())
        .unwrap_or("undefined");
    let (standard, other): (Vec<_>, Vec<_>) = scripts
        .iter()
        .partition(|(name, _)| lifecycle.contains(&name.as_str()));
    if !standard.is_empty() {
        println!("Lifecycle scripts included in {id}:");
        for (name, cmd) in &standard {
            println!("  {name}\n    {}", cmd.as_str().unwrap_or_default())
        }
    }
    if !other.is_empty() {
        if standard.is_empty() {
            println!("Scripts available in {id} via `mod run`:")
        } else {
            println!("available via `mod run`:")
        }
        for (name, cmd) in other {
            println!("  {name}\n    {}", cmd.as_str().unwrap_or_default())
        }
    }
}

pub fn run(args: &[String]) -> Result<i32, String> {
    let selection = super::workspaces::select(args)?;
    let args = &selection.args;
    let mut json = false;
    let mut parseable = false;
    let mut flags = Flags::default();
    let mut pos = vec![];
    let mut it = args.iter();
    while let Some(s) = it.next() {
        match s.as_str() {
            "--json" => json = true,
            "--foreground-scripts" => (),
            "--script-shell" => {
                flags.shell = Some(it.next().ok_or("EUSAGE: missing script shell")?.into())
            }
            s if s.starts_with("--script-shell=") => {
                flags.shell = Some(s["--script-shell=".len()..].into())
            }
            "--parseable" => parseable = true,
            "--ignore-scripts" => flags.ignore = true,
            "--if-present" => flags.if_present = true,
            "--silent" | "-s" => flags.silent = true,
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
        let mut manifest = modpkg_package_json::PackageJson::load(&root)?;
        manifest.normalize()?;
        let pkg = manifest.content;
        if pos.is_empty() {
            if flags.silent {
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
            if parseable {
                let prefix = workspace
                    .as_ref()
                    .map(|s| format!("{s}:"))
                    .unwrap_or_default();
                for (name, cmd) in scripts {
                    println!("{prefix}{name}:{}", cmd.as_str().unwrap_or_default())
                }
            } else {
                list(&pkg, &scripts);
            }
            continue;
        }
        let outcome = run_at(&root, &pkg, &pos[0], &pos[1..], &flags);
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
    if json && pos.is_empty() && !flags.silent {
        println!("{aggregate:#}")
    }
    Ok(exit)
}

fn run_at(
    root: &Path,
    pkg: &Value,
    event: &str,
    args: &[String],
    flags: &Flags,
) -> Result<i32, String> {
    let mut main = RunOptions::new(root, event);
    let mut restart = false;
    if pkg["scripts"].get(event).is_none() {
        match event {
            "restart" => restart = true,
            "env" => main.cmd = Some(if cfg!(windows) { "SET" } else { "env" }.into()),
            "start" if root.join("server.js").is_file() => main.cmd = Some("node server.js".into()),
            _ if flags.if_present => return Ok(0),
            _ => return Err(format!("Missing script: \"{event}\"")),
        }
    }
    main.args = args.to_vec();
    let events = if flags.ignore {
        vec![main]
    } else {
        vec![
            RunOptions::new(root, &format!("pre{event}")),
            main,
            RunOptions::new(root, &format!("post{event}")),
        ]
    };
    for mut opts in events {
        // The npm implementation shells out to npm stop/start. Keep both
        // lifecycles in this process to avoid an npm dependency.
        if restart && opts.event == "restart" {
            if pkg["scripts"].get("stop").is_some() {
                let code = run_at(root, pkg, "stop", &[], flags)?;
                if code != 0 {
                    return Ok(code);
                }
            }
            let code = run_at(root, pkg, "start", args, flags)?;
            if code != 0 {
                return Ok(code);
            }
            continue;
        }
        opts.inherit = true;
        opts.script_shell.clone_from(&flags.shell);
        if let Ok(cwd) = std::env::current_dir() {
            opts.env
                .insert("INIT_CWD".into(), cwd.to_string_lossy().into_owned());
        }
        if let Ok(exe) = std::env::current_exe() {
            opts.env
                .insert("npm_execpath".into(), exe.to_string_lossy().into_owned());
        }
        opts.env.insert("npm_command".into(), "run".into());
        let Some(cmd) = script_command(&opts, pkg) else {
            continue;
        };
        if !flags.silent {
            let id = pkg["_id"]
                .as_str()
                .or_else(|| pkg["name"].as_str())
                .map(|s| format!("{s} "))
                .unwrap_or_default();
            println!("\n> {id}{}\n> {}\n", opts.event, cmd);
            std::io::stdout().flush().map_err(|e| e.to_string())?;
        }
        let result = run_script_pkg(&opts, pkg).map_err(|e| e.to_string())?;
        if result.code != 0 {
            return Ok(result.code);
        }
    }
    Ok(0)
}
