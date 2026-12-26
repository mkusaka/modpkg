//! Local npm exec, from npm/cli lib/commands/exec.js.
pub fn exec(args: &[String]) -> Result<i32, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let selection = super::workspaces::select(args)?;
    let args = selection.args.as_slice();
    let mut call = None;
    let mut packages = vec![];
    let mut rest = args;
    while let Some((arg, tail)) = rest.split_first() {
        let original = rest;
        rest = tail;
        match arg.as_str() {
            "--" => break,
            "--offline" | "--no" | "--no-install" => (),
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
    for (workspace, path) in selection.targets {
        let location = if workspace.is_some() { &path } else { &cwd };
        let code = modpkg_libnpmexec::exec(&path, location, &packages, call, rest)?;
        if code != 0 {
            return Ok(code);
        }
    }
    Ok(0)
}
