//! Optional lookup in an explicitly supplied global installation. Only direct
//! dependencies are eligible. A nested dependency must never satisfy a request.
use crate::{get_bin_from_manifest, local, run_script};
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_run_script::{RunOptions, run_script_pkg};
use std::path::Path;

pub fn exec_global(
    prefix: &Path,
    mut opts: RunOptions,
    request: &str,
    args: &[String],
) -> Result<Option<i32>, String> {
    let spec = npa(request, &opts.path).map_err(|e| e.to_string())?;
    let Some(name) = spec
        .name
        .as_deref()
        .filter(|_| matches!(spec.kind, Kind::Version | Kind::Range))
    else {
        return Ok(None);
    };
    let modules = prefix.join("node_modules");
    let dir = modules.join(name);
    if !dir.join("package.json").is_file() {
        return Ok(None);
    }
    let pkg = local::Directory::open(dir)?;
    if pkg.pkg["name"] != name
        || !pkg.pkg["version"].as_str().is_some_and(|version| {
            spec.raw_spec == "*" || modpkg_node_semver::satisfies(version, &spec.raw_spec)
        })
    {
        return Ok(None);
    }
    let bin = get_bin_from_manifest(&pkg.pkg)?;
    let Some(command) = pkg.command(&bin)? else {
        return Ok(None);
    };
    let host = local::manifest(&opts.path).unwrap_or_default();
    run_script::defaults(&mut opts);
    opts.args = args.to_vec();
    opts.bin_paths.insert(0, modules.join(".bin"));
    opts.cmd = Some(run_script::command(&command, true, &mut opts)?);
    run_script_pkg(&opts, &host)
        .map(|result| Some(result.code))
        .map_err(|e| e.to_string())
}
