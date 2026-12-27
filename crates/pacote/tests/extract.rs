//! Extraction cases translated from npm/pacote test/fetcher.js and real npm archives.
use flate2::{Compression, write::GzEncoder};
use modpkg_pacote::extract;
use std::fs;
use tar::{Builder, EntryType, Header};

fn archive(entries: &[(&str, EntryType, u32, &[u8])]) -> Vec<u8> {
    let mut tar = Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for &(name, kind, mode, data) in entries {
        let mut header = Header::new_gnu();
        header.set_entry_type(kind);
        header.set_mode(mode);
        header.set_size(data.len() as u64);
        // Write literal paths so tar::Builder does not normalize the test inputs.
        header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        if kind.is_symlink() || kind.is_hard_link() {
            header.set_link_name("index.js").unwrap();
        }
        header.set_cksum();
        tar.append(&header, data).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

#[test]
fn global_pax_and_normalized_duplicate_files() {
    let d = tempfile::tempdir().unwrap();
    let data = archive(&[
        (
            "pax_global_header",
            EntryType::XGlobalHeader,
            0o644,
            b"17 comment=hello\n",
        ),
        (
            "package/./dist/cjs/index.js",
            EntryType::Regular,
            0o755,
            b"first",
        ),
        (
            "package/dist/cjs/index.js",
            EntryType::Regular,
            0o644,
            b"last",
        ),
    ]);
    extract(&data, d.path()).unwrap();
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
    let file = d.path().join("dist/cjs/index.js");
    assert_eq!(fs::read(&file).unwrap(), b"last");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o111, 0);
    }
}

#[test]
fn filter_links_and_prefer_explicit_npmignore_in_either_order() {
    use EntryType::*;
    let d = tempfile::tempdir().unwrap();
    let bytes = archive(&[
        ("package/index.js", Regular, 0o644, b"data"),
        ("package/index-hardlink.js", Link, 0o644, b""),
        ("package/index-symlink.js", Symlink, 0o644, b""),
        ("package/.gitignore", Regular, 0o644, b"git"),
        ("package/.npmignore", Regular, 0o644, b"npm"),
        ("package/lib/.npmignore", Regular, 0o644, b"lib"),
        ("package/lib/.gitignore", Regular, 0o644, b"git"),
        (
            "package/no-gitignore-here/.gitignore",
            Regular,
            0o644,
            b"only",
        ),
    ]);
    extract(&bytes, d.path()).unwrap();
    for path in [
        "index-hardlink.js",
        "index-symlink.js",
        ".gitignore",
        "lib/.gitignore",
        "no-gitignore-here/.gitignore",
    ] {
        assert!(d.path().join(path).symlink_metadata().is_err());
    }
    for (path, expected) in [
        ("index.js", "data"),
        (".npmignore", "npm"),
        ("lib/.npmignore", "lib"),
        ("no-gitignore-here/.npmignore", "only"),
    ] {
        assert_eq!(fs::read_to_string(d.path().join(path)).unwrap(), expected);
    }
}

#[test]
fn refuses_escape_and_preexisting_files() {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("dest");
    fs::create_dir(&dest).unwrap();
    fs::write(dest.join("keep"), "old").unwrap();
    for path in [
        "package/keep",
        "package/../outside",
        "package/c:/bad",
        "package/a\\bad",
    ] {
        assert!(
            extract(
                &archive(&[(path, EntryType::Regular, 0o644, b"bad")]),
                &dest
            )
            .is_err(),
            "{path}"
        );
    }
    assert!(!tmp.path().join("outside").exists());
    assert_eq!(fs::read_to_string(dest.join("keep")).unwrap(), "old");
}

#[cfg(unix)]
#[test]
fn ignore_special_mode_bits_and_refuse_preexisting_link_parents() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let d = tempfile::tempdir().unwrap();
    let dest = d.path().join("dest");
    fs::create_dir(&dest).unwrap();
    symlink(d.path(), dest.join("lib")).unwrap();
    let data = archive(&[
        ("package/script.js", EntryType::Regular, 0o7100, b"script"),
        ("package/lib/outside", EntryType::Regular, 0o644, b"bad"),
    ]);
    assert!(extract(&data, &dest).is_err());
    assert!(!d.path().join("outside").exists());
    let mode = dest
        .join("script.js")
        .metadata()
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o7711, 0o700);
}

#[test]
fn truncated_or_corrupt_gzip_trailer_is_rejected() {
    let bytes = archive(&[("package/index.js", EntryType::Regular, 0o644, b"data")]);
    let mut corrupt = bytes.clone();
    corrupt[bytes.len() - 8] ^= 1;
    for data in [&bytes[..bytes.len() - 4], &corrupt] {
        let d = tempfile::tempdir().unwrap();
        assert!(extract(data, d.path()).is_err());
    }
}

#[test]
fn reject_special_files_and_unsafe_pax_paths() {
    let d = tempfile::tempdir().unwrap();
    let dest = d.path().join("dest");
    fs::create_dir(&dest).unwrap();
    let fifo = archive(&[("package/fifo", EntryType::Fifo, 0o644, b"")]);
    assert!(extract(&fifo, &dest).is_err());
    let mut tar = Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    tar.append_pax_extensions([("path", &b"package/../outside"[..])])
        .unwrap();
    let mut header = Header::new_gnu();
    header.set_size(0);
    header.set_mode(0o644);
    tar.append_data(&mut header, "package/safe", &b""[..])
        .unwrap();
    let bytes = tar.into_inner().unwrap().finish().unwrap();
    assert!(extract(&bytes, &dest).is_err());
    assert!(!d.path().join("outside").exists());
}

#[test]
fn uncompressed_posix_tar_with_tgz_extension() {
    // npm/pacote test/fixtures/weird-pkg.tgz is a raw ustar archive.
    let mut tar = Builder::new(Vec::new());
    let mut header = Header::new_ustar();
    header.set_size(3);
    header.set_mode(0o644);
    tar.append_data(&mut header, "weird-pkg/lib/.gitignore", &b"foo"[..])
        .unwrap();
    let d = tempfile::tempdir().unwrap();
    extract(&tar.into_inner().unwrap(), d.path()).unwrap();
    assert_eq!(fs::read(d.path().join("lib/.npmignore")).unwrap(), b"foo");
}

// npm/pacote test/file.js and test/fetcher.js executable bin fixtures.
#[test]
fn make_bins_executable() {
    for (manifest, mode) in [
        (
            r#"{"name":"bin-string","version":"1.2.3","bin":"script.js"}"#,
            0o644,
        ),
        (
            r#"{"name":"bin-object","version":"1.2.3","bin":{"bin-object":"script.js"}}"#,
            0o644,
        ),
        (
            r#"{"name":"bin-object","version":"1.2.3","bin":{"bin-object":"script.js"}}"#,
            0o755,
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let data = archive(&[
            (
                "package/package.json",
                EntryType::Regular,
                0o644,
                manifest.as_bytes(),
            ),
            (
                "package/script.js",
                EntryType::Regular,
                mode,
                b"#!/usr/bin/env node\n",
            ),
        ]);
        modpkg_pacote::file::extract(&data, d.path()).unwrap();
        let permissions = d.path().join("script.js").metadata().unwrap().permissions();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(permissions.mode() & 0o111, 0o111);
        }
        assert!(!permissions.readonly());
    }
}

#[test]
fn missing_bin_is_not_an_extraction_error() {
    let d = tempfile::tempdir().unwrap();
    let data = archive(&[(
        "package/package.json",
        EntryType::Regular,
        0o644,
        br#"{"name":"bin-string","version":"1.2.3","bin":"script.js"}"#,
    )]);
    modpkg_pacote::file::extract(&data, d.path()).unwrap();
    assert!(!d.path().join("script.js").exists());
}

#[cfg(unix)]
#[test]
fn file_bins_cannot_chmod_files_outside_the_archive() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let d = tempfile::tempdir().unwrap();
    let dest = d.path().join("dest");
    fs::create_dir(&dest).unwrap();
    let external = d.path().join("external");
    fs::write(&external, b"keep").unwrap();
    fs::set_permissions(&external, fs::Permissions::from_mode(0o600)).unwrap();
    symlink(&external, dest.join("script.js")).unwrap();
    let bytes = archive(&[("package/package.json", EntryType::Regular, 0o644,
        br#"{"name":"fixture","version":"1.0.0","bin":{"link":"script.js","parent":"../external"}}"#)]);
    modpkg_pacote::file::extract(&bytes, &dest).unwrap();
    assert_eq!(
        external.metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
}
