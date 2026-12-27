//! Load the global prefix without exporting npm configuration into the process.
//! Pass an empty CLI layer for the standalone lookup used by npm's shims.
use modpkg_config::Config;
use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::{Path, PathBuf},
};

pub(super) fn load(
    cwd: &Path,
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    cli: &BTreeMap<String, String>,
) -> Result<(Config, PathBuf), String> {
    let env = vars
        .into_iter()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    let config = Config::discover_from(cwd, &env, cli, None, None).map_err(|e| e.to_string())?;
    let prefix = PathBuf::from(config.get("prefix").ok_or("Missing prefix")?);
    Ok((config, prefix))
}
