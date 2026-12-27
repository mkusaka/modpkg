//! Strict unified text patches from lib/patch.js. Applied only inside the
//! fresh extraction stage, before rebuilding dependencies.
use crate::Error;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

fn failed(msg: impl ToString) -> Error {
    Error::new("EPATCHFAILED", msg.to_string())
}

fn relative(raw: &str) -> Result<&str, Error> {
    let raw = raw.strip_prefix("./").unwrap_or(raw);
    if raw.contains(['\\', ':', '\0'])
        || raw.split('/').any(|p| {
            matches!(p, "" | "." | "..")
                || p.ends_with(['.', ' '])
                || p.eq_ignore_ascii_case("node_modules")
                || p.eq_ignore_ascii_case(".git")
        })
    {
        return Err(Error::new("EPATCHUNSAFE", raw));
    }
    Ok(raw)
}

fn contained(root: &Path, file: &str) -> Result<PathBuf, Error> {
    let mut path = root.to_owned();
    for part in relative(file)?.split('/') {
        path.push(part);
        match path.symlink_metadata() {
            Ok(meta) if meta.is_symlink() => return Err(Error::new("EPATCHUNSAFE", file)),
            Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(failed(err)),
            _ => (),
        }
    }
    Ok(path)
}

pub(crate) fn read(root: &Path, file: &str) -> Result<(String, String), Error> {
    let path = contained(root, file)?;
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err(Error::new("EPATCHNOTFOUND", file));
    }
    let bytes = fs::read(path).map_err(|_| Error::new("EPATCHNOTFOUND", file))?;
    let integrity = modpkg_ssri::from_data(&bytes, "sha512")
        .map_err(failed)?
        .to_string();
    let text = String::from_utf8(bytes).map_err(failed)?;
    Ok((text, integrity))
}

fn filename(header: &str) -> Result<Option<&str>, Error> {
    let name = header.split('\t').next().unwrap_or_default();
    if name == "/dev/null" {
        return Ok(None);
    }
    let name = name
        .strip_prefix("a/")
        .or_else(|| name.strip_prefix("b/"))
        .unwrap_or(name);
    let file = relative(name)?;
    if file.eq_ignore_ascii_case("package.json") {
        return Err(failed("Manifest patches are unsupported"));
    }
    Ok(Some(file))
}

fn span(raw: &str, sign: char) -> Result<(usize, usize), Error> {
    let arg = raw.strip_prefix(sign).ok_or_else(|| failed(raw))?;
    let (start, count) = arg.split_once(',').unwrap_or((arg, "1"));
    let start = start.parse::<usize>().map_err(failed)?;
    let count = count.parse::<usize>().map_err(failed)?;
    Ok((
        if count == 0 {
            start
        } else {
            start.checked_sub(1).ok_or_else(|| failed(raw))?
        },
        count,
    ))
}

fn hunks(lines: &[&str], i: &mut usize, source: &str) -> Result<String, Error> {
    let original: Vec<_> = source.split_inclusive('\n').collect();
    let mut offset = 0;
    let mut written = 0;
    let mut output = String::new();
    let start = *i;
    while let Some(hunk) = lines.get(*i).and_then(|s| s.strip_prefix("@@ ")) {
        let mut parts = hunk.split_whitespace();
        let (old, mut remove) = span(parts.next().unwrap_or_default(), '-')?;
        let (new, mut add) = span(parts.next().unwrap_or_default(), '+')?;
        if parts.next() != Some("@@")
            || old < offset
            || old > original.len()
            || new != written + (old - offset)
        {
            return Err(failed(hunk));
        }
        for line in &original[offset..old] {
            output.push_str(line);
        }
        offset = old;
        written = new;
        *i += 1;
        while remove > 0 || add > 0 {
            let line = lines.get(*i).ok_or_else(|| failed("Truncated hunk"))?;
            let kind = line
                .as_bytes()
                .first()
                .ok_or_else(|| failed("Missing hunk prefix"))?;
            if !matches!(*kind, b'-' | b'+' | b' ') {
                return Err(failed("Invalid hunk prefix"));
            }
            *i += 1;
            let mut text = line[1..].to_owned();
            if lines.get(*i) == Some(&"\\ No newline at end of file") {
                *i += 1;
            } else {
                text.push('\n');
            }
            if *kind != b'+' {
                if remove == 0 || original.get(offset) != Some(&text.as_str()) {
                    return Err(failed("Patch context mismatch"));
                }
                remove -= 1;
                offset += 1;
            }
            if *kind != b'-' {
                if add == 0 {
                    return Err(failed("Hunk count mismatch"));
                }
                output.push_str(&text);
                written += 1;
                add -= 1;
            }
        }
    }
    if *i == start {
        return Err(failed("Missing hunk"));
    }
    for line in &original[offset..] {
        output.push_str(line);
    }
    Ok(output)
}

pub fn apply(root: &Path, diff: &str) -> Result<(), Error> {
    if diff.is_empty() {
        return Ok(());
    }
    if diff.contains('\0') {
        return Err(failed("Binary diff unsupported"));
    }
    let lines: Vec<_> = diff.lines().collect();
    let mut i = 0;
    let mut applied = false;
    while let Some(line) = lines.get(i) {
        i += 1;
        if line.is_empty()
            || line.starts_with("diff --git ")
            || line.starts_with("index ")
            || line.starts_with("new file mode 100644")
            || line.starts_with("deleted file mode ")
            || line.starts_with("===")
        {
            continue;
        }
        let before = filename(
            line.strip_prefix("--- ")
                .ok_or_else(|| failed("Invalid diff header"))?,
        )?;
        let after = filename(
            lines
                .get(i)
                .and_then(|s| s.strip_prefix("+++ "))
                .ok_or_else(|| failed("Missing new path"))?,
        )?;
        i += 1;
        if before.is_some() && after.is_some() && before != after {
            return Err(failed("Renaming files is unsupported"));
        }
        let file = before.or(after).ok_or_else(|| failed("Missing path"))?;
        let target = contained(root, file)?;
        let original = if before.is_none() {
            if target.symlink_metadata().is_ok() {
                return Err(failed("Added file already exists"));
            }
            String::new()
        } else {
            if !target.symlink_metadata().is_ok_and(|m| m.is_file()) {
                return Err(failed("Missing file"));
            }
            fs::read_to_string(&target).map_err(failed)?
        };
        let crlf = original.contains("\r\n");
        let normalized = original.replace("\r\n", "\n");
        let patched = hunks(&lines, &mut i, &normalized)?;
        if after.is_none() {
            if !patched.is_empty() {
                return Err(failed("Incomplete deletion"));
            }
            fs::remove_file(target).map_err(failed)?;
        } else {
            let content = if crlf {
                patched.replace('\n', "\r\n")
            } else {
                patched
            };
            if before.is_none() {
                fs::create_dir_all(target.parent().unwrap()).map_err(failed)?;
                fs::File::create_new(target)
                    .map_err(failed)?
                    .write_all(content.as_bytes())
                    .map_err(failed)?;
            } else {
                fs::write(target, content).map_err(failed)?;
            }
        }
        applied = true;
    }
    if !applied {
        return Err(failed("Empty patch"));
    }
    Ok(())
}

#[test]
fn patch_integrity() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("patch");
    let hash = || read(dir.path(), "patch").unwrap().1;
    fs::write(&path, "hello").unwrap();
    let hello = hash();
    assert!(hello.starts_with("sha512-"));
    fs::write(&path, b"hello").unwrap();
    assert_eq!(hello, hash());
    fs::write(&path, "world").unwrap();
    assert_ne!(hello, hash());
}
