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
    let delimiter = if cfg!(windows) { ";" } else { ":" };
    let mut prefix = OsString::new();
    // Only the caller's explicit binPaths may already be PATH lists. Reject
    // delimiters in generated project directories via join_paths below.
    for bin in &opts.bin_paths {
        if bin
            .as_os_str()
            .as_encoded_bytes()
            .contains(&delimiter.as_bytes()[0])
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
        prefix.push(delimiter);
    }
    let mut paths = Vec::new();
    for dir in cwd.ancestors() {
        paths.push(dir.join("node_modules").join(".bin"));
    }
    // npm gives every project .bin priority over the node-gyp shim.
    if let Some(shim) = shim {
        paths.push(shim.to_owned());
    }
    prefix
        .push(env::join_paths(paths).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?);
    let mut lists = opts
        .env
        .iter()
        .filter(|(key, _)| key.eq_ignore_ascii_case("path"))
        .map(|(_, value)| value.as_str())
        .peekable();
    if lists.peek().is_none() {
        if let Some(path) = env::var_os("PATH") {
            prefix.push(delimiter);
            prefix.push(path);
        }
        return Ok(prefix);
    }
    // npm appends an empty final component for an explicitly empty PATH.
    // Never restore the host search path after a caller has cleared it.
    prefix.push(delimiter);
    // Compare literal strings, including quotes, trailing separators and
    // empty entries. Deduplicate only against earlier PATH keys.
    let mut seen = std::collections::HashSet::new();
    let mut previous = None;
    for value in lists.filter(|s| !s.is_empty()) {
        let Some(prior) = previous.replace(value) else {
            prefix.push(value);
            continue;
        };
        seen.extend(prior.split(delimiter));
        for item in value.split(delimiter) {
            if !seen.contains(item) {
                prefix.push(delimiter);
                prefix.push(item);
            }
        }
    }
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

    #[test]
    fn an_explicit_empty_path_keeps_the_empty_suffix() {
        let dir = tempfile::tempdir().unwrap();
        let shim = dir.path().join("node-gyp-bin");
        let mut opts = RunOptions::new(dir.path(), "test");
        opts.env.insert("PATH".into(), String::new());
        let path = set_path(&opts, dir.path(), Some(&shim)).unwrap();
        let expected = env::join_paths(
            dir.path()
                .ancestors()
                .map(|d| d.join("node_modules").join(".bin"))
                .chain([shim.clone(), std::path::PathBuf::new()]),
        )
        .unwrap();
        assert_eq!(path, expected);
        opts.env.insert("Path".into(), String::new());
        assert_eq!(set_path(&opts, dir.path(), Some(&shim)).unwrap(), expected);
    }

    #[test]
    fn quoted_components_and_embedded_empty_entries_are_literal() {
        let dir = tempfile::tempdir().unwrap();
        let mut opts = RunOptions::new(dir.path(), "test");
        let sep = if cfg!(windows) { ";" } else { ":" };
        let first = ["", "\"a b\"", "", "a"].join(sep);
        opts.env.insert("PATH".into(), first.clone());
        let single = set_path(&opts, dir.path(), None).unwrap();
        assert!(single.to_string_lossy().ends_with(&first));
        opts.env
            .insert("Path".into(), ["", "a", "a b", "a b", "b"].join(sep));
        opts.env.insert("path".into(), ["a b", "b", "c"].join(sep));
        let merged = set_path(&opts, dir.path(), None).unwrap();
        let expected = ["", "\"a b\"", "", "a", "a b", "a b", "b", "c"].join(sep);
        assert!(merged.to_string_lossy().ends_with(&expected));
    }
}
