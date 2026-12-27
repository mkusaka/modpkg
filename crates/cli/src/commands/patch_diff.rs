//! Compare clean and edited files as in npm/cli lib/utils/patch-diff.js.
use similar::TextDiff;
use std::{collections::BTreeMap, fs, io, path::Path};

fn list(
    dir: &Path,
    prefix: &str,
    files: &mut BTreeMap<String, [bool; 2]>,
    side: usize,
) -> io::Result<()> {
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
            list(&entry.path(), &format!("{file}/"), files, side)?;
        } else if kind.is_file() {
            files.entry(file).or_default()[side] = true;
        }
    }
    Ok(())
}

pub(super) struct Changes {
    pub diff: String,
    pub manifest_changed: bool,
}

pub(super) fn diff(base: &Path, edit: &Path) -> io::Result<Changes> {
    // Read only entries positively identified as regular files on each side.
    // A skipped symlink may have the same name as a file in the opposite tree.
    let mut files = BTreeMap::new();
    list(base, "", &mut files, 0)?;
    list(edit, "", &mut files, 1)?;
    let mut result = String::new();
    let mut manifest_changed = false;
    for (file, [before, after]) in files {
        let left = before.then(|| fs::read(base.join(&file))).transpose()?;
        let right = after.then(|| fs::read(edit.join(&file))).transpose()?;
        if left == right {
            continue;
        }
        if file.eq_ignore_ascii_case("package.json") {
            manifest_changed = true;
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
    Ok(Changes {
        diff: result,
        manifest_changed,
    })
}

// npm/cli test/lib/utils/patch-diff.js
#[cfg(test)]
mod tests {
    use super::*;

    fn tree(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (file, text) in files {
            let path = dir.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
        }
        dir
    }

    #[test]
    fn round_trip() {
        let base = tree(&[
            ("mod.js", "hello\n"),
            ("del.js", "remove me\n"),
            ("lib/deep/x.js", "before\n"),
            ("keep.js", "same\n"),
        ]);
        let edit = tree(&[
            ("mod.js", "world\n"),
            ("add.js", "brand new\n"),
            ("lib/deep/x.js", "after\n"),
            ("keep.js", "same\n"),
        ]);
        let changes = diff(base.path(), edit.path()).unwrap();
        for expected in [
            "--- a/mod.js",
            "+++ b/mod.js",
            "-hello",
            "+world",
            "--- /dev/null",
            "+++ b/add.js",
            "+brand new",
            "--- a/del.js",
            "+++ /dev/null",
            "-remove me",
            "--- a/lib/deep/x.js",
            "+++ b/lib/deep/x.js",
        ] {
            assert!(changes.diff.contains(expected), "{}", changes.diff);
        }
        assert!(!changes.diff.contains("====") && !changes.diff.contains("keep.js"));
        modpkg_arborist::apply_patch_to_dir(base.path(), &changes.diff).unwrap();
        for file in ["mod.js", "lib/deep/x.js", "add.js", "keep.js"] {
            assert_eq!(
                fs::read(base.path().join(file)).unwrap(),
                fs::read(edit.path().join(file)).unwrap()
            );
        }
        assert!(!base.path().join("del.js").exists());
        assert!(diff(base.path(), edit.path()).unwrap().diff.is_empty());
    }

    #[test]
    fn manifest_and_ignored_entries() {
        let make = |v| {
            tree(&[
                ("index.js", v),
                ("node_modules/dep/index.js", v),
                (".git/HEAD", v),
                ("package.json", v),
                ("sub/package.json", v),
            ])
        };
        let base = make("1\n");
        let edit = make("2\n");
        let changes = diff(base.path(), edit.path()).unwrap();
        assert!(changes.manifest_changed);
        for name in ["node_modules", "HEAD", "a/package.json\t"] {
            assert!(!changes.diff.contains(name));
        }
        assert!(changes.diff.contains("a/sub/package.json") && changes.diff.contains("a/index.js"));
        fs::write(edit.path().join("package.json"), "1\n").unwrap();
        let only_code = diff(base.path(), edit.path()).unwrap();
        assert!(!only_code.manifest_changed);
        assert_eq!(only_code.diff, changes.diff);
    }

    #[cfg(unix)]
    #[test]
    fn skip_symlinks() {
        let base = tree(&[("real.js", "a\n")]);
        let edit = tree(&[("real.js", "b\n")]);
        std::os::unix::fs::symlink(base.path().join("real.js"), edit.path().join("link.js"))
            .unwrap();
        let result = diff(base.path(), edit.path()).unwrap().diff;
        assert!(result.contains("real.js") && !result.contains("link.js"));
        fs::write(base.path().join("link.js"), "old\n").unwrap();
        let changed = diff(base.path(), edit.path()).unwrap().diff;
        assert!(changed.contains("--- a/link.js\t\n+++ /dev/null") && !changed.contains("+a\n"));
    }
}
