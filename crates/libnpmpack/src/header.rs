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

pub(super) fn portable(path: &Path, mode: u32, size: u64) -> io::Result<Header> {
    let mut header = Header::new_ustar();
    header.set_path(path)?;
    let bytes = header.as_mut_bytes();
    octal(&mut bytes[100..108], mode.into())?;
    octal(&mut bytes[124..136], size)?;
    octal(&mut bytes[136..148], 499_162_500)?;
    bytes[148..156].fill(b' ');
    bytes[156] = b'0';
    octal(&mut bytes[329..337], 0)?;
    octal(&mut bytes[337..345], 0)?;
    let checksum = bytes.iter().map(|n| u64::from(*n)).sum();
    octal(&mut bytes[148..156], checksum)?;
    Ok(header)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_package_json() {
        let h = portable(Path::new("package/package.json"), 0o644, 110).unwrap();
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
