//! Local tarball.js / untar.js. Never execute package scripts for comparisons.
use globset::GlobBuilder;
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use std::{collections::HashMap, fs, path::Path};

#[derive(PartialEq, Eq)]
pub struct File {
    pub mode: &'static str,
    pub data: Vec<u8>,
}
pub struct Source {
    pub version: String,
    pub files: Vec<String>,
    pub refs: HashMap<String, File>,
}

pub fn read(raw: &str, cwd: &Path, files: &[String]) -> Result<Source, String> {
    let spec = npa(raw, cwd).map_err(|e| e.to_string())?;
    let path = Path::new(spec.fetch_spec.as_deref().ok_or("Missing diff path")?);
    let temp;
    let root = match spec.kind {
        Kind::Directory => path.canonicalize().map_err(|e| e.to_string())?,
        Kind::File => {
            if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
                return Err("Expected regular tarball file".into());
            }
            let bytes = fs::read(path).map_err(|e| e.to_string())?;
            temp = tempfile::tempdir().map_err(|e| e.to_string())?;
            modpkg_pacote::extract(&bytes, temp.path()).map_err(|e| format!("EDIFFUNTAR: {e}"))?;
            temp.path().canonicalize().map_err(|e| e.to_string())?
        }
        _ => return Err("ENOTSUP: diff supports local directories or gzip tarballs".into()),
    };
    if !root
        .join("package.json")
        .symlink_metadata()
        .is_ok_and(|m| m.is_file())
    {
        return Err("Expected regular package.json in diff source".into());
    }
    let pkg = PackageJson::load(&root)?.content;
    let mut source = Source {
        version: pkg["version"].as_str().unwrap_or("undefined").into(),
        files: vec![],
        refs: HashMap::new(),
    };
    let mut filters = vec![];
    for name in files {
        let pattern = name.trim_start_matches("./").replace('\\', "/");
        let glob = GlobBuilder::new(&pattern)
            .literal_separator(true)
            .build()
            .map_err(|e| e.to_string())?;
        filters.push((pattern, glob.compile_matcher()));
    }
    let bins = modpkg_npm_packlist::bins(&pkg);
    for name in modpkg_npm_packlist::packlist(&root, &pkg).map_err(|e| e.to_string())? {
        if !filters.is_empty()
            && !filters.iter().any(|(pattern, glob)| {
                name.starts_with(pattern)
                    || glob.is_match(&name)
                    || pattern.starts_with('*')
                        && Path::new(&name)
                            .file_name()
                            .is_some_and(|s| glob.is_match(s))
            })
        {
            continue;
        }
        let path = root.join(&name);
        if name.chars().any(char::is_control)
            || !path.symlink_metadata().is_ok_and(|m| m.is_file())
            || !path.canonicalize().is_ok_and(|p| p.starts_with(&root))
        {
            return Err("EDIFFUNTAR: invalid diff input".into());
        }
        let executable = bins.contains(&name);
        #[cfg(unix)]
        let executable = {
            use std::os::unix::fs::PermissionsExt;
            executable
                || path
                    .metadata()
                    .map_err(|e| e.to_string())?
                    .permissions()
                    .mode()
                    & 0o111
                    != 0
        };
        let mode = if executable { "100755" } else { "100644" };
        let data = fs::read(path).map_err(|e| e.to_string())?;
        source.refs.insert(name.clone(), File { mode, data });
        source.files.push(name);
    }
    Ok(source)
}
