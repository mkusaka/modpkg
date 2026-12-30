//! node-tar portable regular-file headers. Omitted uid/gid are all NULs.
//! Small octal fields end with a space unless the final digit needs it.
use std::{io, path::Path};
use tar::Header;

fn octal(field: &mut [u8], n: u64) -> io::Result<()> {
    let width = field.len() - 2;
    let digits = format!("{n:0width$o}");
    if digits.len() > width + 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "tar number out of range",
        ));
    }
    field.fill(0);
    field[..digits.len()].copy_from_slice(digits.as_bytes());
    if digits.len() == width {
        field[width] = b' ';
    }
    Ok(())
}

// node-tar slices the string at 99 UTF-16 units, then Buffer.write
// fits complete UTF-8 characters in 100 bytes. Only 99 leading ASCII
// characters can hit the string limit before reaching that byte limit.
fn fallback_name(name: &str) -> &str {
    let end = if name.as_bytes()[..99].is_ascii() {
        99
    } else {
        name.floor_char_boundary(100)
    };
    &name[..end]
}

fn split(path: &str) -> (&str, &str, bool) {
    if path.len() < 100 {
        return ("", path, !path.is_ascii());
    }
    if let Some((prefix, name)) = path
        .rmatch_indices('/')
        .find(|(i, _)| *i <= 155)
        .map(|(i, _)| (&path[..i], &path[i + 1..]))
    {
        if name.len() <= 100 {
            return (prefix, name, !path.is_ascii());
        }
        return (prefix, fallback_name(name), true);
    }
    ("", fallback_name(path), true)
}

fn portable(path: &str, mode: u32, size: u64, kind: u8) -> io::Result<Header> {
    let mut header = Header::new_ustar();
    let (prefix, name, _) = split(path);
    let bytes = header.as_mut_bytes();
    bytes[..name.len()].copy_from_slice(name.as_bytes());
    bytes[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
    octal(&mut bytes[100..108], mode.into())?;
    octal(&mut bytes[124..136], size)?;
    octal(&mut bytes[136..148], 499_162_500)?;
    bytes[148..156].fill(b' ');
    bytes[156] = kind;
    octal(&mut bytes[329..337], 0)?;
    octal(&mut bytes[337..345], 0)?;
    let checksum = bytes.iter().map(|n| u64::from(*n)).sum();
    octal(&mut bytes[148..156], checksum)?;
    Ok(header)
}

// The decimal byte count includes its own digits and the trailing newline.
fn field(key: &str, value: &str) -> String {
    let suffix = format!(" {key}={value}\n");
    let mut len = suffix.len() + 1;
    while len != suffix.len() + len.to_string().len() {
        len = suffix.len() + len.to_string().len();
    }
    format!("{len}{suffix}")
}

pub(super) fn append<W: io::Write>(
    tar: &mut tar::Builder<W>,
    path: &str,
    mode: u32,
    data: &[u8],
) -> io::Result<()> {
    if path.contains('\0')
        || path.split('/').any(|s| matches!(s, "" | "." | ".."))
        || Path::new(path)
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid archive path",
        ));
    }
    let target = format!("package/{path}");
    if split(&target).2 {
        let name = format!("PaxHeader/{}", path.rsplit('/').next().unwrap_or_default());
        // Pax.encode slices before applying the header's path/prefix split.
        let units: Vec<_> = name.encode_utf16().take(99).collect();
        let name = String::from_utf16_lossy(&units);
        let body = field("path", &target)
            + &field("mtime", "499162500")
            + &field("size", &data.len().to_string());
        tar.append(
            &portable(&name, 0o644, body.len() as u64, b'x')?,
            body.as_bytes(),
        )?;
    }
    tar.append(&portable(&target, mode, data.len() as u64, b'0')?, data)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_package_json() {
        let h = portable("package/package.json", 0o644, 110, b'0').unwrap();
        let b = h.as_bytes();
        assert_eq!(&b[100..108], b"000644 \0");
        assert_eq!(&b[108..124], &[0u8; 16]);
        assert_eq!(&b[124..136], b"0000000156 \0");
        assert_eq!(&b[136..148], b"3560116604 \0");
        assert_eq!(&b[148..157], b"011550 \x000");
        assert_eq!(&b[329..345], b"000000 \x00000000 \0");
    }
    #[test]
    fn full_width_octal() {
        let mut field = [0; 8];
        octal(&mut field, 0o7777777).unwrap();
        assert_eq!(&field, b"7777777\0");
        assert!(octal(&mut field, 0o10000000).is_err());
    }
}

#[test]
fn pax_records_include_byte_lengths() {
    assert_eq!(field("size", "6"), "9 size=6\n");
    assert_eq!(field("size", "10"), "11 size=10\n");
    assert_eq!(
        field("path", "package/日本語.txt"),
        "30 path=package/日本語.txt\n"
    );
    assert_eq!(
        split(&format!("package/{}", "a".repeat(92))),
        ("package", "a".repeat(92).as_str(), false)
    );
    let mut tar = tar::Builder::new(Vec::new());
    assert!(append(&mut tar, "../outside", 0o644, &[]).is_err());
}

// npm/cli 7acc3775 node-tar pax.js encode and header.js splitPrefix.
// Each pair is the PAX and file checksum from node-tar for one data byte.
#[test]
fn portable_header_checksums_match_multibyte_names() {
    for (name, pax, file) in [
        ("x".repeat(108), "034525", "036342"),
        ("é".repeat(54), "053206", "052622"),
        ("字".repeat(38), "053266", "052703"),
        ("😀".repeat(26), "050700", "050311"),
        ("x".repeat(88) + "😀.txt", "035433", "035757"),
        ("x".repeat(98) + "é.txt", "034530", "036726"),
    ] {
        let mut tar = tar::Builder::new(Vec::new());
        append(&mut tar, &name, 0o644, b"x").unwrap();
        let data = tar.into_inner().unwrap();
        assert_eq!(&data[148..154], pax.as_bytes(), "{name}");
        assert_eq!(&data[1172..1178], file.as_bytes(), "{name}");
        let mut archive = tar::Archive::new(data.as_slice());
        let entry = archive.entries().unwrap().next().unwrap().unwrap();
        let expected = format!("package/{name}");
        assert_eq!(entry.path_bytes().as_ref(), expected.as_bytes());
    }
}
