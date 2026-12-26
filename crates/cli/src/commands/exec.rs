//! Local npm exec, from npm/cli lib/commands/exec.js.
pub fn exec(args: &[String]) -> Result<i32, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    // Once the executable is present, all remaining arguments belong to it.
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        match arg.as_str() {
            "--" => {
                index = args.len();
                break;
            }
            "--workspace" | "-w" | "--package" | "--call" | "-c" | "--script-shell" => index += 2,
            a if a.starts_with('-') => index += 1,
            _ => break,
        }
    }
    let mut cli_args = args.to_vec();
    if index < args.len() {
        cli_args.insert(index, "--".into())
    }
    let selection = super::workspaces::select(&cli_args)?;
    let prefix = selection
        .workspace_prefix
        .as_deref()
        .unwrap_or(&selection.targets[0].1);
    let mut cli = std::collections::BTreeMap::new();
    let args = selection.args.as_slice();
    let mut call = None;
    let mut packages = vec![];
    let mut rest = args;
    while let Some((arg, tail)) = rest.split_first() {
        let original = rest;
        rest = tail;
        match arg.as_str() {
            "--" => break,
            "--no" | "--no-install" | "--yes" | "-y" | "--ignore-scripts" => (),
            "--offline" => {
                cli.insert("offline".into(), "true".into());
            }
            "--script-shell" => {
                let (shell, tail) = rest.split_first().ok_or("EUSAGE: missing shell")?;
                rest = tail;
                cli.insert("script-shell".into(), shell.clone());
            }
            s if s.starts_with("--script-shell=") => {
                cli.insert(
                    "script-shell".into(),
                    s["--script-shell=".len()..].to_owned(),
                );
            }
            "--package" | "--call" | "-c" => {
                let (value, tail) = rest
                    .split_first()
                    .ok_or_else(|| format!("EUSAGE: missing value for {arg}"))?;
                rest = tail;
                if arg == "--package" {
                    packages.push(value.clone())
                } else {
                    call = Some(value.as_str())
                }
            }
            s if s.starts_with("--package=") => packages.push(s[10..].to_owned()),
            s if s.starts_with("--call=") => call = Some(&s[7..]),
            s if s.starts_with('-') => return Err(format!("EUSAGE: unsupported exec option {s}")),
            _ => {
                rest = original;
                break;
            }
        }
    }
    let cfg = modpkg_config::Config::load_with_cli(prefix, &cli).map_err(|e| e.to_string())?;
    let env = super::script_env::script_env(&cfg, prefix, "exec");
    for (workspace, path) in selection.targets {
        let location = if workspace.is_some() { &path } else { &cwd };
        let mut opts = modpkg_run_script::RunOptions::new(location, "npx");
        opts.env = env.clone();
        opts.script_shell = cfg
            .get("script-shell")
            .filter(|s| !s.is_empty())
            .map(Into::into);
        let code = modpkg_libnpmexec::exec_with_options(&path, opts, &packages, call, rest)?;
        if code != 0 {
            return Ok(code);
        }
    }
    Ok(0)
}
