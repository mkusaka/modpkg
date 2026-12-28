use super::RunOptions;
use std::{env, ffi::OsString, io, path::Path};

pub fn set_path(opts: &RunOptions, cwd: &Path, shim: Option<&Path>) -> io::Result<OsString> {
    set_path_with(opts, cwd, shim, |warning| {
        eprintln!("mod warn run-script {warning}")
    })
}

fn set_path_with(
    opts: &RunOptions,
    cwd: &Path,
    shim: Option<&Path>,
    mut warn: impl FnMut(&str),
) -> io::Result<OsString> {
    let delimiter = if cfg!(windows) { ';' } else { ':' };
    let mut prefix = OsString::new();
    // Only the caller's explicit binPaths may already be PATH lists. Reject
    // delimiters in generated project directories via join_paths below.
    for bin in &opts.bin_paths {
        if bin
            .as_os_str()
            .as_encoded_bytes()
            .contains(&(delimiter as u8))
        {
            let context = if opts.event.is_empty() {
                "script execution".to_owned()
            } else {
                format!("{:?} script", opts.event)
            };
            warn(&format!(
                "Path contains delimiter (\"{delimiter}\"), {context} may not behave as expected."
            ));
        }
        prefix.push(bin);
        prefix.push(delimiter.to_string());
    }
    let mut paths = Vec::new();
    for dir in cwd.ancestors() {
        paths.push(dir.join("node_modules").join(".bin"));
    }
    // npm gives every project .bin priority over the node-gyp shim.
    if let Some(shim) = shim {
        paths.push(shim.to_owned());
    }
    let mut inherited = Vec::<std::path::PathBuf>::new();
    for (_, value) in opts
        .env
        .iter()
        .filter(|(key, _)| key.eq_ignore_ascii_case("path"))
    {
        if !value.is_empty() {
            let previous = inherited.len();
            for path in env::split_paths(value) {
                // npm/run-script v11.0.0 lib/set-path.js compares strings.
                // Path equality would collapse "bin" and "bin/".
                if !inherited[..previous]
                    .iter()
                    .any(|p| p.as_os_str() == path.as_os_str())
                {
                    inherited.push(path);
                }
            }
        }
    }
    if inherited.is_empty()
        && let Some(path) = env::var_os("PATH")
    {
        inherited.extend(env::split_paths(&path));
    }
    paths.extend(inherited);
    prefix
        .push(env::join_paths(paths).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?);
    Ok(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bin_delimiter_warning() {
        let dir = tempfile::tempdir().unwrap();
        let bin = if cfg!(windows) {
            r"C:\first;D:\second"
        } else {
            "/first:/second"
        };
        for (event, context) in [("test", r#""test" script"#), ("", "script execution")] {
            let mut opts = RunOptions::new(dir.path(), event);
            opts.bin_paths.push(bin.into());
            let mut warnings = Vec::new();
            let path = set_path_with(&opts, dir.path(), None, |warning| {
                warnings.push(warning.to_owned())
            })
            .unwrap();
            assert!(path.to_string_lossy().starts_with(bin));
            assert_eq!(warnings.len(), 1);
            assert!(warnings[0].contains("delimiter"));
            assert!(warnings[0].contains(context));
        }
    }

    #[test]
    fn path_deduplication_uses_literal_entries_from_previous_keys() {
        let dir = tempfile::tempdir().unwrap();
        let mut opts = RunOptions::new(dir.path(), "test");
        for (key, items) in [("PATH", &["a", "a"][..]), ("Path", &["a/", "a", "./a"][..])] {
            let list = env::join_paths(items).unwrap().into_string().unwrap();
            opts.env.insert(key.into(), list);
        }
        let path = set_path(&opts, dir.path(), None).unwrap();
        let suffix = env::join_paths(["a", "a", "a/", "./a"]).unwrap();
        assert!(path.to_string_lossy().ends_with(suffix.to_str().unwrap()));
    }

    #[test]
    fn merge_path_keys() {
        let dir = tempfile::tempdir().unwrap();
        let mut opts = RunOptions::new(dir.path(), "test");
        opts.env.insert("PATH".into(), "first".into());
        opts.env.insert(
            "Path".into(),
            env::join_paths(["first", "second"])
                .unwrap()
                .into_string()
                .unwrap(),
        );
        let path = set_path(&opts, dir.path(), None).unwrap();
        let paths = env::split_paths(&path).collect::<Vec<_>>();
        assert_eq!(
            &paths[paths.len() - 2..],
            &[Path::new("first"), Path::new("second")]
        );
    }
}
