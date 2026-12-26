use super::RunOptions;
use std::{env, ffi::OsString, io, path::Path};

pub fn set_path(opts: &RunOptions, cwd: &Path) -> io::Result<OsString> {
    let mut paths = opts.bin_paths.clone();
    for dir in cwd.ancestors() {
        paths.push(dir.join("node_modules").join(".bin"));
    }
    let mut inherited = Vec::new();
    for (_, value) in opts
        .env
        .iter()
        .filter(|(key, _)| key.eq_ignore_ascii_case("path"))
    {
        inherited.extend(env::split_paths(value));
    }
    if inherited.is_empty()
        && let Some(path) = env::var_os("PATH")
    {
        inherited.extend(env::split_paths(&path));
    }
    paths.extend(inherited);
    env::join_paths(paths).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))
}
