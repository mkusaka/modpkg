//! Compare clean and edited files as in npm/cli lib/utils/patch-diff.js.
use similar::TextDiff;
use std::{collections::BTreeSet, fs, io, path::Path};

fn list(dir: &Path, prefix: &str, files: &mut BTreeSet<String>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| io::Error::other("Invalid filename"))?;
        if prefix.is_empty() && name == super::update::MARKER {
            continue;
        }
        if name.eq_ignore_ascii_case(".git") || name.eq_ignore_ascii_case("node_modules") {
            continue;
        }
        if name.contains(['\\', ':'])
            || name.chars().any(char::is_control)
            || name.ends_with([' ', '.'])
        {
            return Err(io::Error::other("EPATCHUNSAFE: unsupported filename"));
        }
        let file = format!("{prefix}{name}");
        let kind = entry.file_type()?;
        if kind.is_dir() {
            list(&entry.path(), &format!("{file}/"), files)?;
        } else if kind.is_file() {
            files.insert(file);
        } else {
            return Err(io::Error::other(
                "EPATCHUNSAFE: links and special files are unsupported",
            ));
        }
    }
    Ok(())
}

fn contents(dir: &Path, file: &str) -> io::Result<Option<Vec<u8>>> {
    match fs::read(dir.join(file)) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
pub(super) fn diff(base: &Path, edit: &Path) -> io::Result<String> {
    let mut files = BTreeSet::new();
    list(base, "", &mut files)?;
    list(edit, "", &mut files)?;
    let mut result = String::new();
    for file in files {
        let left = contents(base, &file)?;
        let right = contents(edit, &file)?;
        if left == right {
            continue;
        }
        if file.eq_ignore_ascii_case("package.json") {
            eprintln!(
                "mod warn patch changes to package.json are not included in patches and were ignored"
            );
            continue;
        }
        let name = |prefix: &str, present: bool| {
            if present {
                format!("{prefix}/{file}\t")
            } else {
                String::from("/dev/null\t")
            }
        };
        let a = name("a", left.is_some());
        let b = name("b", right.is_some());
        let text = |bytes: Option<Vec<u8>>| {
            String::from_utf8(bytes.unwrap_or_default())
                .ok()
                .filter(|s| !s.contains('\0'))
                .ok_or_else(|| io::Error::other(format!("EPATCHFAILED: binary change in {file}")))
        };
        let old = text(left)?;
        let new = text(right)?;
        if old == new {
            return Err(io::Error::other(format!(
                "EPATCHFAILED: empty file change in {file}"
            )));
        }
        result.push_str(
            &TextDiff::from_lines(&old, &new)
                .unified_diff()
                .context_radius(4)
                .header(&a, &b)
                .to_string(),
        );
    }
    Ok(result)
}
