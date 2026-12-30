use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};

pub fn fix_bin(file: &Path) -> io::Result<()> {
    fix_bin_with_mode(file, None)
}

/// Apply a requested Unix mode or derive execute bits from existing read
/// permissions when the caller has no explicit policy.
pub fn fix_bin_with_mode(file: &Path, mode: Option<u32>) -> io::Result<()> {
    fix(
        file,
        mode,
        |f, buf| f.read(buf),
        |file| {
            drop(file);
            Ok(())
        },
    )
}

#[cfg(unix)]
fn set_mode(
    mode: u32,
    requested: Option<u32>,
    chmod: impl FnOnce(u32) -> io::Result<()>,
) -> io::Result<()> {
    let required = requested.map_or(mode | ((mode & 0o444) >> 2), |m| m & 0o777);
    if mode & required != required {
        chmod(required)?;
    }
    Ok(())
}

fn fix(
    file: &Path,
    requested: Option<u32>,
    read: impl FnOnce(&mut fs::File, &mut [u8]) -> io::Result<usize>,
    close: impl FnOnce(fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let metadata = fs::metadata(file)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        set_mode(metadata.permissions().mode(), requested, |mode| {
            fs::set_permissions(file, fs::Permissions::from_mode(mode))
        })?;
    }
    #[cfg(not(unix))]
    let _ = (metadata, requested);
    let Ok(mut input) = fs::File::open(file) else {
        return Ok(());
    };
    let mut prefix = [0; 2048];
    let count = read(&mut input, &mut prefix).unwrap_or(0);
    let prefix = &prefix[..count];
    if prefix.starts_with(b"#!")
        && let Some(end) = prefix.iter().position(|&b| b == b'\n')
        && end > 3
        && prefix[end - 1] == b'\r'
    {
        let mut replacement =
            tempfile::NamedTempFile::new_in(file.parent().unwrap_or(Path::new(".")))?;
        replacement.write_all(&prefix[..end - 1])?;
        replacement.write_all(&prefix[end..])?;
        io::copy(&mut input, &mut replacement)?;
        replacement
            .as_file()
            .set_permissions(input.metadata()?.permissions())?;
        let _ = close(input);
        replacement.persist(file)?;
    } else {
        let _ = close(input);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOS: &str = "#!/usr/bin/env node\r\nconsole.log('hello')\r\n";
    const UNIX: &str = "#!/usr/bin/env node\nconsole.log('hello')\r\n";

    fn fixture(text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("bin");
        fs::write(&path, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        }
        (tmp, path)
    }

    fn check(file: &Path, text: &str) {
        assert_eq!(fs::read_to_string(file).unwrap(), text);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(file).unwrap().permissions().mode() & 0o777,
                0o755
            );
        }
    }

    // npm/bin-links v7.0.1 test/fix-bin.js "fix windows hashbang"
    // and "dont fix non-windows hashbang file": the first CRLF must
    // follow a nonempty command and fit entirely in the 2048-byte read.
    #[test]
    fn hashbang_detection_stops_at_the_first_read_boundary() {
        for (width, convert) in [(0, false), (1, true), (2044, true), (2045, false)] {
            let command = "a".repeat(width);
            let source = format!("#!{command}\r\nconsole.log('é')\r\n");
            let (_tmp, file) = fixture(&source);
            fix_bin_with_mode(&file, Some(0o755)).unwrap();
            if convert {
                check(&file, &source.replacen("\r\n", "\n", 1));
            } else {
                check(&file, &source);
            }
        }
    }

    #[test]
    fn failed_read() {
        let (_tmp, file) = fixture(DOS);
        let mut closed = false;
        fix(
            &file,
            None,
            |_, _| Err(io::Error::other("read failed")),
            |_| {
                closed = true;
                Ok(())
            },
        )
        .unwrap();
        assert!(closed);
        check(&file, DOS);
    }

    #[test]
    fn failed_close() {
        let (_tmp, file) = fixture(DOS);
        fix(
            &file,
            None,
            |f, buf| f.read(buf),
            |_| Err(io::Error::other("close failed")),
        )
        .unwrap();
        check(&file, UNIX);
    }

    #[test]
    fn custom_exec_mode() {
        for newline in [DOS, UNIX] {
            let (_tmp, file) = fixture(newline);
            fix_bin_with_mode(&file, Some(0o755)).unwrap();
            check(&file, UNIX);
        }
    }

    #[cfg(unix)]
    #[test]
    fn skip_chmod() {
        set_mode(0o755, Some(0o755), |_| panic!("already executable")).unwrap();
        set_mode(0o775, Some(0o755), |_| panic!("already executable")).unwrap();
    }
}
