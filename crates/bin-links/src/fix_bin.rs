use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};

pub fn fix_bin(file: &Path) -> io::Result<()> {
    let mut input = fs::File::open(file)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = input.metadata()?.permissions().mode();
        let executable = mode | ((mode & 0o444) >> 2);
        if mode != executable {
            input.set_permissions(fs::Permissions::from_mode(executable))?;
        }
    }
    let mut prefix = [0; 2048];
    let count = input.read(&mut prefix)?;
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
        drop(input);
        replacement.persist(file)?;
    }
    Ok(())
}
