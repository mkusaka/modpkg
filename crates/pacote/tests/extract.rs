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

// npm/pacote v22.0.1 test/fetcher.js "extract" compares cached and
// uncached outputs. Exercise node-tar's Zstandard signature across a
// frame boundary inside a file, then recheck the installed bytes.
#[test]
fn verified_zstd_replay_checks_all_frames_and_isolates_writes() {
    use modpkg_pacote::extracted::{
        ExtractionCache, VerifiedContent, extract_verified, matches_verified,
    };
    use modpkg_ssri::{Integrity, from_data};
    use ruzstd::encoding::{CompressionLevel, compress_to_vec};

    let mut tar = Builder::new(Vec::new());
    let mut header = Header::new_ustar();
    header.set_mode(0o644);
    header.set_size(5);
    tar.append_data(&mut header, "package/item", &b"hello"[..])
        .unwrap();
    let plain = tar.into_inner().unwrap();
    let mut bytes = compress_to_vec(&plain[..514], CompressionLevel::Fastest);
    bytes.extend(compress_to_vec(&plain[514..], CompressionLevel::Fastest));
    let digest = from_data(&bytes, "sha512").unwrap().to_string();
    let pin = Integrity::parse(&digest).unwrap();
    let content = || VerifiedContent::from_reader(&bytes[..], &pin, None).unwrap();
    let cache = ExtractionCache::default();
    for source in [None, Some(&cache), Some(&cache)] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("item");
        extract_verified(content(), &digest, dir.path(), source).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"hello");
        assert!(matches_verified(content(), dir.path()).unwrap());
        fs::write(&path, "other").unwrap();
        let error = matches_verified(content(), dir.path()).unwrap_err();
        assert_eq!(error.to_string(), "file contents changed");
        assert_eq!(fs::read(&path).unwrap(), b"other");
    }
}

// npm/cli 7acc3775 node-tar unpack.js CHECKPATH, DEFAULT_MAX_DEPTH.
#[test]
fn depth_after_strip_counts_dot_components_before_normalizing() {
    use EntryType::Regular;
    for (dots, expected) in [(1023, "replace"), (1024, "keep")] {
        let dir = tempfile::tempdir().unwrap();
        let path = format!("package/{}index.js", "./".repeat(dots));
        let bytes = archive(&[
            ("package/index.js", Regular, 0o644, b"keep"),
            ("long", EntryType::new(b'N'), 0o644, path.as_bytes()),
            ("package/physical", Regular, 0o644, b"replace"),
            ("package/next", Regular, 0o644, b"next"),
        ]);
        let warnings = modpkg_pacote::extract_with_conflicts(&bytes, dir.path()).unwrap();
        if dots == 1024 {
            assert_eq!(warnings, [modpkg_pacote::ArchiveConflict::ExcessiveDepth]);
        } else {
            assert!(warnings.is_empty());
        }
        let index = fs::read_to_string(dir.path().join("index.js")).unwrap();
        assert_eq!(index, expected, "{dots}");
        assert!(!dir.path().join("physical").exists());
        assert_eq!(fs::read(dir.path().join("next")).unwrap(), b"next");
    }
}

// npm/cli 7acc3775 node-tar unpack.js CHECKPATH counts empty components.
// Preserve its nonfatal warning for every alias of the verified archive.
#[test]
fn depth_warnings_survive_verified_archive_replay() {
    use EntryType::Regular;
    use modpkg_pacote::ArchiveConflict::ExcessiveDepth;
    use modpkg_pacote::extracted::{
        ExtractionCache, VerifiedContent, extract_verified_with_conflicts,
    };
    use modpkg_ssri::{Integrity, from_data};

    let path = format!("package/dir/{}index.js", "/".repeat(1023));
    let bytes = archive(&[
        ("long", EntryType::new(b'N'), 0o644, path.as_bytes()),
        ("package/physical", Regular, 0o644, b"skip"),
        ("package/next", Regular, 0o644, b"next"),
    ]);
    let hash = from_data(&bytes, "sha512").unwrap().to_string();
    let pin = Integrity::parse(&hash).unwrap();
    let cache = ExtractionCache::default();
    for source in [None, Some(&cache), Some(&cache)] {
        let dir = tempfile::tempdir().unwrap();
        let content = VerifiedContent::from_reader(&bytes[..], &pin, None).unwrap();
        assert!(content.as_slice().is_some());
        let warnings = extract_verified_with_conflicts(content, &hash, dir.path(), source).unwrap();
        assert_eq!(warnings, [ExcessiveDepth]);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(fs::read(dir.path().join("next")).unwrap(), b"next");
    }
}

// npm/cli 7acc3775 node-tar pax.js parseKVLine and parse.js META.
#[test]
fn empty_old_pax_linkpath_keeps_the_regular_file() {
    for (record, empty) in [
        ("12 linkpath\n", true),
        ("13 linkpath=\n", true),
        ("19 linkpath=target\n", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let bytes = archive(&[
            ("pax", EntryType::new(b'X'), 0o644, record.as_bytes()),
            ("package/index.js", EntryType::Regular, 0o644, b"keep"),
        ]);
        let result = extract(&bytes, dir.path());
        let path = dir.path().join("index.js");
        if empty {
            result.unwrap();
            assert_eq!(fs::read(path).unwrap(), b"keep");
        } else {
            // Native policy still rejects a target override.
            assert!(result.is_err());
            assert!(path.symlink_metadata().is_err());
        }
    }
}

// npm/cli 7acc3775 node-tar header.js and parse.js: a missing path
// rejects the header before EX is cleared, but a later X can replace it.
#[test]
fn empty_extended_paths_skip_files_until_the_next_name() {
    use EntryType::Regular;
    let pax = EntryType::new(b'X');
    for record in ["7 path\n", "8 path=\n", "9 path=\0\n"] {
        let dir = tempfile::tempdir().unwrap();
        let bytes = archive(&[
            ("package/keep", Regular, 0o644, b"keep"),
            ("pax", pax, 0o644, record.as_bytes()),
            ("package/keep", Regular, 0o644, b"skip"),
            ("package/skip", Regular, 0o644, b"skip"),
            ("pax", pax, 0o644, b"22 path=package/other\n"),
            ("package/after", Regular, 0o644, b"after"),
        ]);
        extract(&bytes, dir.path()).unwrap();
        assert_eq!(fs::read(dir.path().join("keep")).unwrap(), b"keep");
        assert_eq!(fs::read(dir.path().join("other")).unwrap(), b"after");
        assert!(!dir.path().join("skip").exists());
        assert!(!dir.path().join("after").exists());
    }
}

// npm/cli 7acc3775 node-tar parse.js "path is required". A missing
// name does not hide a valid following member or become a filename.
#[test]
fn unnamed_files_do_not_hide_named_members() {
    for size in [0, 3, 513] {
        let data = vec![b'x'; size];
        let blank = ("", EntryType::Regular, 0o644, data.as_slice());
        let root = tempfile::tempdir().unwrap();
        let err = extract(&archive(&[blank]), root.path()).unwrap_err();
        assert_eq!(err.to_string(), "unrecognized archive");
        let mixed = archive(&[
            blank,
            ("package/a", EntryType::Regular, 0o644, b"first"),
            blank,
            ("package/b", EntryType::Regular, 0o644, b"last"),
            blank,
        ]);
        extract(&mixed, root.path()).unwrap();
        assert_eq!(fs::read(root.path().join("a")).unwrap(), b"first");
        assert_eq!(fs::read(root.path().join("b")).unwrap(), b"last");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    }
}

// npm/cli 7acc3775 node-tar types.js normalFsTypes and parse.js EX.
// Only a valid non-meta header consumes pending extended fields.
#[test]
fn vendor_headers_consume_but_do_not_apply_pending_pax_fields() {
    use EntryType::Regular;
    for flag in b"AIMVqD07gNX" {
        let dir = tempfile::tempdir().unwrap();
        let bytes = archive(&[
            ("package/keep", Regular, 0o644, b"keep"),
            ("pax", EntryType::new(b'X'), 0o644, b"8 path=\n"),
            ("package/meta", EntryType::new(*flag), 0o644, b""),
            ("package/next", Regular, 0o644, b"next"),
        ]);
        extract(&bytes, dir.path()).unwrap();
        let next = dir.path().join("next");
        assert_eq!(next.exists(), b"AIMVq".contains(flag), "{flag}");
        assert!(!dir.path().join("meta").exists());
    }
}

// npm/cli 7acc3775 node-tar header.js exForFields excludes metadata.
// A nameless vendor header fails the path check without consuming EX.
#[test]
fn pending_path_survives_unnamed_metadata_and_size_skips_vendor_headers() {
    use EntryType::Regular;
    let pax = EntryType::new(b'X');
    for flag in b"NXgAq" {
        let dir = tempfile::tempdir().unwrap();
        let bytes = archive(&[
            ("pax", pax, 0o644, b"22 path=package/other\n"),
            ("", EntryType::new(*flag), 0o644, b""),
            ("package/first", Regular, 0o644, b"first"),
            ("pax", pax, 0o644, b"10 size=4\n"),
            ("package/vendor", EntryType::new(b'A'), 0o644, b""),
            ("package/last", Regular, 0o644, b"last!"),
        ]);
        extract(&bytes, dir.path()).unwrap();
        assert_eq!(fs::read(dir.path().join("other")).unwrap(), b"first");
        assert_eq!(fs::read(dir.path().join("last")).unwrap(), b"last!");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}

// npm/cli 7acc3775 node-tar parse.js checks the name before deciding
// whether a member is metadata, a directory, a link or a filtered device.
#[test]
fn unnamed_non_files_do_not_establish_or_interrupt_an_archive() {
    // Include global PAX and both printable and binary vendor flags.
    for flag in b"1234567NXg8ADZ\x01\x09\x20\x7f\x82\xff" {
        let blank = ("", EntryType::new(*flag), 0o644, &b"package/unwanted"[..]);
        let root = tempfile::tempdir().unwrap();
        let err = extract(&archive(&[blank]), root.path()).unwrap_err();
        assert_eq!(err.to_string(), "unrecognized archive");
        let mixed = archive(&[
            blank,
            ("package/a", EntryType::Regular, 0o644, b"first"),
            blank,
            ("package/b", EntryType::Regular, 0o644, b"last"),
        ]);
        extract(&mixed, root.path()).unwrap();
        assert_eq!(fs::read(root.path().join("a")).unwrap(), b"first");
        assert_eq!(fs::read(root.path().join("b")).unwrap(), b"last");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    }
}

// npm/cli 7acc3775 node-tar parse.js "linkpath required". Only a
// well-formed link can count as a valid entry before pacote filters it.
#[test]
fn links_without_targets_do_not_establish_a_valid_archive() {
    for kind in [EntryType::Link, EntryType::Symlink] {
        let mut link = Header::new_ustar();
        link.set_entry_type(kind);
        link.set_size(0);
        link.set_mode(0o644);
        let mut tar = Builder::new(Vec::new());
        tar.append_data(&mut link, "package/link", std::io::empty())
            .unwrap();
        let root = tempfile::tempdir().unwrap();
        let err = extract(&tar.into_inner().unwrap(), root.path()).unwrap_err();
        assert_eq!(err.to_string(), "unrecognized archive");
        let bytes = archive(&[("package/link", kind, 0o644, b"")]);
        extract(&bytes, root.path()).unwrap();
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }
}

// npm/cli 7acc3775 node-tar parse.js "linkpath forbidden". A malformed
// file cannot displace a previous file or count as a valid tar by itself.
#[test]
fn forbidden_link_names_do_not_establish_a_valid_archive() {
    for flag in b"034567ADVNX" {
        let kind = EntryType::new(*flag);
        let mut bad = Header::new_ustar();
        bad.set_entry_type(kind);
        bad.set_path("package/index.js").unwrap();
        bad.set_link_name("ordinary.js").unwrap();
        bad.set_size(17);
        bad.set_mode(0o644);
        bad.set_cksum();
        let mut tar = Builder::new(Vec::new());
        tar.append(&bad, &[b'x'; 17][..]).unwrap();
        let root = tempfile::tempdir().unwrap();
        let err = extract(&tar.into_inner().unwrap(), root.path()).unwrap_err();
        assert_eq!(err.to_string(), "unrecognized archive");
        assert!(!root.path().join("index.js").exists());

        let mut tar = Builder::new(Vec::new());
        let mut file = Header::new_ustar();
        file.set_size(4);
        file.set_mode(0o644);
        tar.append_data(&mut file, "package/index.js", &b"keep"[..])
            .unwrap();
        tar.append(&bad, &[b'x'; 17][..]).unwrap();
        tar.append_data(&mut file, "package/next", &b"next"[..])
            .unwrap();
        extract(&tar.into_inner().unwrap(), root.path()).unwrap();
        assert_eq!(fs::read(root.path().join("index.js")).unwrap(), b"keep");
        assert_eq!(fs::read(root.path().join("next")).unwrap(), b"next");
    }
}

// npm/cli 7acc3775 node-tar parse.js skips invalid metadata before
// processing OldGnuLongPath or OldExtendedHeader payloads.
#[test]
fn forbidden_metadata_link_names_cannot_rename_the_next_member() {
    for (flag, body) in [
        (b'N', "package/renamed\0"),
        (b'X', "24 path=package/renamed\n"),
    ] {
        let mut marker = Header::new_ustar();
        marker.set_entry_type(EntryType::new(flag));
        marker.set_link_name("ordinary.js").unwrap();
        marker.set_size(body.len() as u64);
        marker.set_mode(0o644);
        let mut tar = Builder::new(Vec::new());
        tar.append_data(&mut marker, "package/marker", body.as_bytes())
            .unwrap();
        let mut file = Header::new_ustar();
        file.set_size(4);
        file.set_mode(0o644);
        tar.append_data(&mut file, "package/next", &b"next"[..])
            .unwrap();
        let root = tempfile::tempdir().unwrap();
        extract(&tar.into_inner().unwrap(), root.path()).unwrap();
        assert_eq!(fs::read(root.path().join("next")).unwrap(), b"next");
        assert!(!root.path().join("renamed").exists());
    }
}

// npm/cli 7acc3775 node-tar parse.js CONSUMEHEADER preserves EX across
// linkpath errors. A valid filtered directory does consume the override.
#[test]
fn invalid_link_headers_do_not_consume_a_pending_member_name() {
    for (flag, body) in [
        (b'N', "package/renamed\0"),
        (b'X', "24 path=package/renamed\n"),
    ] {
        for kind in b"012567" {
            let mut tar = Builder::new(Vec::new());
            let mut marker = Header::new_ustar();
            marker.set_entry_type(EntryType::new(flag));
            marker.set_size(body.len() as u64);
            marker.set_mode(0o644);
            tar.append_data(&mut marker, "package/marker", body.as_bytes())
                .unwrap();
            let mut middle = Header::new_ustar();
            middle.set_entry_type(EntryType::new(*kind));
            if matches!(*kind, b'0' | b'6' | b'7') {
                middle.set_link_name("ordinary.js").unwrap();
            }
            middle.set_size(0);
            middle.set_mode(0o644);
            tar.append_data(&mut middle, "package/middle", std::io::empty())
                .unwrap();
            let mut file = Header::new_ustar();
            file.set_size(4);
            file.set_mode(0o644);
            tar.append_data(&mut file, "package/next", &b"next"[..])
                .unwrap();
            let root = tempfile::tempdir().unwrap();
            extract(&tar.into_inner().unwrap(), root.path()).unwrap();
            let name = if *kind == b'5' { "next" } else { "renamed" };
            assert_eq!(fs::read(root.path().join(name)).unwrap(), b"next");
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
        }
    }
}

// npm/cli 7acc3775 node-tar parse.js EMITMETA applies OldGnuLongPath
// to one file, decoding UTF-8 and ignoring padding after the first NUL.
#[test]
fn old_gnu_names_keep_unicode_and_ignore_bytes_after_the_nul() {
    let long = EntryType::new(b'N');
    let file = EntryType::Regular;
    let name = "package/長い.js\0discard".as_bytes();
    let bytes = archive(&[
        ("long", long, 0o644, name),
        ("package/physical", file, 0o644, b"first"),
        ("long", long, 0o644, b"package/x\x80.js\0unused"),
        ("package/physical", file, 0o644, b"second"),
        ("long", long, 0o644, b"package/sub/.gitignore"),
        ("package/physical", file, 0o644, b"rules"),
        ("package/physical", file, 0o644, b"last"),
    ]);
    let root = tempfile::tempdir().unwrap();
    extract(&bytes, root.path()).unwrap();
    let read = |name: &str| fs::read_to_string(root.path().join(name)).unwrap();
    assert_eq!(read("長い.js"), "first");
    assert_eq!(read("x\u{fffd}.js"), "second");
    assert_eq!(read("sub/.npmignore"), "rules");
    assert_eq!(read("physical"), "last");
}

// npm/cli 7acc3775 node-tar header.js decString and pacote/lib/fetcher.js
// filter. Two invalid byte sequences can resolve to the same decoded name.
#[test]
fn malformed_utf8_is_decoded_before_duplicate_and_ignore_handling() {
    let mut tar = Builder::new(Vec::new());
    for (path, byte, body) in [
        ("package/bad~.js", 0x80, "first"),
        ("package/bad~.js", 0xfa, "second"),
        ("package/dir~/.npmignore", 0x80, "explicit"),
        ("package/dir~/.gitignore", 0xc0, "fallback"),
    ] {
        let mut header = Header::new_ustar();
        header.set_mode(0o644);
        header.set_path(path).unwrap();
        header.as_mut_bytes()[path.find('~').unwrap()] = byte;
        header.set_size(body.len() as u64);
        header.set_cksum();
        tar.append(&header, body.as_bytes()).unwrap();
    }
    let root = tempfile::tempdir().unwrap();
    extract(&tar.into_inner().unwrap(), root.path()).unwrap();
    let read = |name: &str| fs::read_to_string(root.path().join(name)).unwrap();
    assert_eq!(read("bad\u{fffd}.js"), "second");
    assert_eq!(read("dir\u{fffd}/.npmignore"), "explicit");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
}

#[test]
fn strip_one_skips_files_that_would_replace_the_destination() {
    let bytes = archive(&[
        ("README", EntryType::Regular, 0o644, &[b'a'; 513]),
        ("package/index.js", EntryType::Regular, 0o644, b"keep"),
        ("NOTICE", EntryType::Regular, 0o644, b"after"),
    ]);
    let root = tempfile::tempdir().unwrap();
    extract(&bytes, root.path()).unwrap();
    assert_eq!(fs::read(root.path().join("index.js")).unwrap(), b"keep");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

// npm/cli 7acc3775 node-tar parse.js enters the meta state only for
// entries with size > 0. Zero-length markers are not path assignments.
#[test]
fn empty_metadata_leaves_physical_and_pending_paths_intact() {
    for flag in *b"NXg" {
        let marker = EntryType::new(flag);
        let long = EntryType::new(b'N');
        let bytes = archive(&[
            ("package/empty", marker, 0o644, b""),
            ("package/physical", EntryType::Regular, 0o644, b"first"),
            ("package/path", long, 0o644, b"package/long\0"),
            ("package/empty", marker, 0o644, b""),
            ("package/unused", EntryType::Regular, 0o644, b"second"),
            ("package/next", EntryType::Regular, 0o644, b"third"),
        ]);
        let root = tempfile::tempdir().unwrap();
        extract(&bytes, root.path()).unwrap();
        let read = |name: &str| fs::read_to_string(root.path().join(name)).unwrap();
        assert_eq!(read("physical"), "first");
        assert_eq!(read("long"), "second");
        assert_eq!(read("next"), "third");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 3);
    }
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
        ("package/dist/plain", EntryType::Regular, 0o644, b"old"),
        ("package/dist/plain", EntryType::Regular, 0o755, b"new"),
        ("package/dist/control", EntryType::Regular, 0o755, b""),
    ]);
    extract(&data, d.path()).unwrap();
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
    let file = d.path().join("dist/cjs/index.js");
    assert_eq!(fs::read(&file).unwrap(), b"last");
    let plain = d.path().join("dist/plain");
    assert_eq!(fs::read(&plain).unwrap(), b"new");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |file: &std::path::Path| file.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), mode(&d.path().join("dist/control")));
        assert_eq!(mode(&plain) & 0o111, 0);
        let cache = modpkg_pacote::extracted::ExtractionCache::default();
        let pin = modpkg_ssri::from_data(&data, "sha512").unwrap().to_string();
        for _ in 0..2 {
            let staged = tempfile::tempdir().unwrap();
            cache.extract(&pin, &data, staged.path()).unwrap();
            for name in ["dist/cjs/index.js", "dist/plain"] {
                let original = d.path().join(name);
                let copy = staged.path().join(name);
                assert_eq!(mode(&copy), mode(&original));
                assert_eq!(fs::read(copy).unwrap(), fs::read(original).unwrap());
            }
        }
    }
}

#[test]
fn legacy_directory_headers_do_not_create_files_or_hide_children() {
    use EntryType::Regular;
    let d = tempfile::tempdir().unwrap();
    let data = archive(&[
        ("package/", Regular, 0o755, b""),
        ("package/unused/", Regular, 0o755, b""),
        ("package/dist/", Regular, 0o755, b""),
        ("package/dist/tool.js", Regular, 0o644, b"tool"),
        ("package/dist/", Regular, 0o755, b""),
        ("package/empty", Regular, 0o644, b""),
    ]);
    extract(&data, d.path()).unwrap();
    assert!(!d.path().join("unused").exists());
    assert!(d.path().join("empty").is_file());
    assert_eq!(fs::read(d.path().join("dist/tool.js")).unwrap(), b"tool");

    let invalid = archive(&[("package/../unused/", Regular, 0o755, b"")]);
    assert!(extract(&invalid, d.path()).is_err());
}

// npm/cli 7acc3775 node-tar header.js treats type '0' ending in '/'
// as a directory regardless of the size recorded by the writer.
#[test]
fn directory_bodies_do_not_block_children_or_replace_files() {
    for kind in [EntryType::Regular, EntryType::Directory] {
        let dir = tempfile::tempdir().unwrap();
        let bytes = archive(&[
            ("package/index.js", EntryType::Regular, 0o644, b"keep"),
            ("package/index.js/", kind, 0o755, b"skip"),
            ("package/dist/", kind, 0o755, &[b'x'; 513]),
            ("package/dist/tool.js", EntryType::Regular, 0o644, b"tool"),
        ]);
        extract(&bytes, dir.path()).unwrap();
        let read = |path: &str| fs::read(dir.path().join(path)).unwrap();
        assert_eq!(read("index.js"), b"keep");
        assert_eq!(read("dist/tool.js"), b"tool");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}

#[test]
fn gnu_metadata_only_is_not_a_package_even_with_a_payload() {
    for flag in *b"DVa8!" {
        let kind = EntryType::new(flag);
        for payload in [b"".as_slice(), b"metadata"] {
            let dest = tempfile::tempdir().unwrap();
            let marker = ("package/docs", kind, 0o755, payload);
            let error = extract(&archive(&[marker]), dest.path()).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
            assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 0);

            let manifest = (
                "package/package.json",
                EntryType::Regular,
                0o644,
                b"{}".as_slice(),
            );
            extract(&archive(&[marker, manifest]), dest.path()).unwrap();
            assert_eq!(fs::read(dest.path().join("package.json")).unwrap(), b"{}");
            assert!(!dest.path().join("docs").exists());
        }
    }
}

// npm/cli 7acc3775 node-tar header.js, types.js and read-entry.js.
// NUL denotes a regular file. Other non-printable unknown flags are ignored.
#[test]
fn nonprintable_vendor_flags_cannot_replace_a_legacy_file() {
    for flag in [1, 9, 32, 127, 130, 255] {
        let mut tar = Builder::new(Vec::new());
        for (path, tag, data) in [
            ("package/index.js", 0, &b"keep"[..]),
            ("package/index.js", flag, &[0; 513][..]),
            ("package/next", b'0', &b"next"[..]),
        ] {
            let mut header = Header::new_ustar();
            header.set_path(path).unwrap();
            header.set_mode(0o644);
            header.set_size(data.len() as u64);
            header.as_mut_bytes()[156] = tag;
            header.set_cksum();
            tar.append(&header, data).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        extract(&tar.into_inner().unwrap(), dir.path()).unwrap();
        assert_eq!(fs::read(dir.path().join("index.js")).unwrap(), b"keep");
        assert_eq!(fs::read(dir.path().join("next")).unwrap(), b"next");
        let only = archive(&[("package/skip", EntryType::new(flag), 0o644, b"")]);
        assert!(extract(&only, dir.path()).is_err());
        assert!(!dir.path().join("skip").exists());
    }
}

// npm/cli 7acc3775 node-tar types.js and read-entry.js ignore unknown
// type flags. Their contents must not become files or replace an earlier one.
#[test]
fn unknown_printable_tags_are_drained_before_the_next_header() {
    let bytes = archive(&[
        ("package/index.js", EntryType::Regular, 0o644, b"keep"),
        ("package/index.js", EntryType::new(b'a'), 0o644, &[0; 513]),
        ("package/other", EntryType::new(b'8'), 0o644, b"8"),
        ("package/other", EntryType::new(b'!'), 0o644, b"!"),
        ("package/next", EntryType::Regular, 0o644, b"after"),
    ]);
    let root = tempfile::tempdir().unwrap();
    extract(&bytes, root.path()).unwrap();
    assert_eq!(fs::read(root.path().join("index.js")).unwrap(), b"keep");
    assert_eq!(fs::read(root.path().join("next")).unwrap(), b"after");
    assert!(!root.path().join("other").exists());
}

#[test]
fn empty_gnu_dump_markers_are_filtered_but_contiguous_files_are_extracted() {
    let dest = tempfile::tempdir().unwrap();
    let dump = EntryType::new(b'D');
    let contiguous = EntryType::new(b'7');
    let data = archive(&[
        ("package/unused", dump, 0o755, b""),
        ("package/docs", dump, 0o755, b""),
        ("package/docs/guide", contiguous, 0o644, b"guide"),
    ]);
    extract(&data, dest.path()).unwrap();
    assert!(!dest.path().join("unused").exists());
    assert_eq!(fs::read(dest.path().join("docs/guide")).unwrap(), b"guide");

    let metadata = archive(&[("package/docs", dump, 0o755, b"metadata")]);
    assert!(extract(&metadata, dest.path()).is_err());
    let volume = archive(&[("package/volume", EntryType::new(b'V'), 0o644, b"")]);
    assert!(extract(&volume, dest.path()).is_err());
    assert!(!dest.path().join("volume").exists());
    assert_eq!(fs::read(dest.path().join("docs/guide")).unwrap(), b"guide");
    let invalid = archive(&[("package/../docs", dump, 0o755, b"")]);
    assert!(extract(&invalid, dest.path()).is_err());
}

#[test]
fn npmignore_precedence_uses_archive_paths_before_stripping_and_normalization() {
    use EntryType::Regular;
    let d = tempfile::tempdir().unwrap();
    let data = archive(&[
        ("package/docs/./.npmignore", Regular, 0o644, b"first"),
        ("package/docs/.gitignore", Regular, 0o644, b"second"),
        ("package/lib/.npmignore", Regular, 0o644, b"explicit"),
        ("other/lib/.gitignore", Regular, 0o644, b"other"),
        ("package/src/.gitignore", Regular, 0o644, b"old"),
        ("package/src/.gitignore", Regular, 0o644, b"new"),
        ("package/bin/.npmignore", Regular, 0o644, b"initial"),
        ("package/bin/.npmignore", Regular, 0o644, b"final"),
        ("package/bin/.gitignore", Regular, 0o644, b"ignored"),
    ]);
    extract(&data, d.path()).unwrap();
    for (name, content) in [
        ("docs", "second"),
        ("lib", "other"),
        ("src", "new"),
        ("bin", "final"),
    ] {
        let dir = d.path().join(name);
        assert_eq!(fs::read_to_string(dir.join(".npmignore")).unwrap(), content);
        assert!(!dir.join(".gitignore").exists());
    }
}

// npm/cli 7acc3775 pacote/lib/fetcher.js #tarxOptions: basename
// precedes node-tar's path normalization in unpack.js.
#[test]
fn trailing_dot_segments_preserve_the_literal_ignore_name() {
    use EntryType::Regular;
    let d = tempfile::tempdir().unwrap();
    let data = archive(&[
        ("package/.gitignore/.", Regular, 0o644, b"literal"),
        ("package/./.gitignore", Regular, 0o644, b"renamed"),
        ("package/lib/.gitignore//.", Regular, 0o644, b"nested"),
    ]);
    extract(&data, d.path()).unwrap();
    for (name, content) in [
        (".gitignore", "literal"),
        (".npmignore", "renamed"),
        ("lib/.gitignore", "nested"),
    ] {
        assert_eq!(fs::read_to_string(d.path().join(name)).unwrap(), content);
    }
    assert!(!d.path().join("lib/.npmignore").exists());
}

#[test]
fn pax_path_overrides_apply_before_npmignore_filtering() {
    let mut tar = Builder::new(Vec::new());
    for (i, (path, body)) in [
        ("package/docs/.npmignore", b"explicit"),
        ("package/docs/.gitignore", b"rejected"),
    ]
    .into_iter()
    .enumerate()
    {
        tar.append_pax_extensions([("path", path.as_bytes())])
            .unwrap();
        let mut header = Header::new_ustar();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, format!("package/source-{i}"), &body[..])
            .unwrap();
    }
    let d = tempfile::tempdir().unwrap();
    extract(&tar.into_inner().unwrap(), d.path()).unwrap();
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
    let docs = d.path().join("docs");
    assert_eq!(fs::read(docs.join(".npmignore")).unwrap(), b"explicit");
    assert!(!docs.join(".gitignore").exists());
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

// npm/pacote v22.0.1 test/fetcher.js "extract" and lib/fetcher.js
// allowGitIgnore. The flag affects only the ignore-file rename.
#[test]
fn allow_git_ignore_preserves_both_names_without_enabling_links() {
    use EntryType::*;
    use modpkg_pacote::file::FileFetcher;

    let tmp = tempfile::tempdir().unwrap();
    let bytes = archive(&[
        (
            "package/package.json",
            Regular,
            0o644,
            br#"{"name":"sample","version":"1.0.0"}"#,
        ),
        ("package/.gitignore", Regular, 0o644, b"git"),
        ("package/lib/.npmignore", Regular, 0o644, b"npm"),
        ("package/lib/.gitignore", Regular, 0o644, b"both"),
        ("package/skip", Symlink, 0o644, b""),
    ]);
    fs::write(tmp.path().join("sample.tgz"), bytes).unwrap();
    let cache = tmp.path().join("cache");
    let source = FileFetcher::open(tmp.path(), "sample.tgz", &cache, false).unwrap();
    let dest = tempfile::tempdir().unwrap();
    source.with_git_ignore(true).extract(dest.path()).unwrap();
    let read = |name: &str| fs::read_to_string(dest.path().join(name)).unwrap();
    assert_eq!(read(".gitignore"), "git");
    assert_eq!(read("lib/.npmignore"), "npm");
    assert_eq!(read("lib/.gitignore"), "both");
    assert!(!dest.path().join(".npmignore").exists());
    assert!(dest.path().join("skip").symlink_metadata().is_err());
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

// npm/pacote v22.0.1 lib/file.js extract() reads package.json before
// test/file.js "make bins executable", including on Windows.
#[test]
fn file_extraction_requires_an_archive_manifest_on_every_platform() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("package.json"), "{}").unwrap();
    let missing = archive(&[("package/index.js", EntryType::Regular, 0o644, b"code")]);
    let err = modpkg_pacote::file::extract(&missing, root.path()).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(err.to_string(), "missing package.json");

    let root = tempfile::tempdir().unwrap();
    let malformed = archive(&[("package/package.json", EntryType::Regular, 0o644, b"{bad")]);
    assert!(modpkg_pacote::file::extract(&malformed, root.path()).is_err());

    let root = tempfile::tempdir().unwrap();
    let valid = archive(&[(
        "package/package.json",
        EntryType::Regular,
        0o644,
        br#"{"name":"demo"}"#,
    )]);
    modpkg_pacote::file::extract(&valid, root.path()).unwrap();
}

// npm/pacote v22.0.1 test/file.js "make bins executable".
// lib/file.js reads the complete bin list before applying executable bits.
#[test]
fn malformed_bin_array_fails_before_marking_any_script_executable() {
    use EntryType::Regular;
    let root = tempfile::tempdir().unwrap();
    let bytes = archive(&[
        (
            "package/package.json",
            Regular,
            0o644,
            br#"{"name":"demo","bin":["tool",null]}"#,
        ),
        ("package/tool", Regular, 0o644, b"contents"),
    ]);
    let error = modpkg_pacote::file::extract(&bytes, root.path()).unwrap_err();
    assert_eq!(
        error.to_string(),
        r#"The "path" argument must be of type string. Received null"#
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::metadata(root.path().join("tool")).unwrap();
        assert_eq!(meta.permissions().mode() & 0o111, 0);
    }
}

// npm/cli 7acc3775 node-tar header.js decNumber and pacote/lib/fetcher.js
// entryMode. No permissions other than the execute bits come from the header.
#[cfg(unix)]
#[test]
fn absent_and_binary_modes_use_pacote_file_defaults() {
    use std::os::unix::fs::PermissionsExt;

    for (field, executable) in [
        ([0; 8], false),
        ([b' '; 8], false),
        (*b"abc     ", false),
        (*b"abcdefgh", false),
        (*b"88888888", false),
        (*b"+       ", false),
        (*b"-       ", false),
        (*b"++755   ", false),
        (*b"-8888   ", false),
        (*b"- 755   ", false),
        (*b"  x0755 ", false),
        (*b"\0unknown", false),
        (*b"\0\xff755   ", false),
        (*b" \0\xfe     ", false),
        (*b"x\0\xff     ", false),
        (*b"888\0\xff   ", false),
        (*b"-\0\xff     ", false),
        ([0x80, 0, 0, 0, 0, 0, 1, 0xed], true),
        ([0x80, 0, 0, 0, 0, 0, 1, 0xa4], false),
        ([0x80, 0, 0, 1, 0, 0, 1, 0xed], true),
        ([0x80, 0x1f, 0xff, 0xff, 0xff, 0xff, 1, 0xa4], false),
    ] {
        let mut tar = Builder::new(Vec::new());
        let mut header = Header::new_ustar();
        header.set_path("package/script.js").unwrap();
        header.set_size(4);
        header.as_mut_bytes()[100..108].copy_from_slice(&field);
        header.set_cksum();
        tar.append(&header, &b"data"[..]).unwrap();
        let dest = tempfile::tempdir().unwrap();
        extract(&tar.into_inner().unwrap(), dest.path()).unwrap();
        let path = dest.path().join("script.js");
        let mode = path.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o100 != 0, executable);
        assert_eq!(mode & 0o7000, 0);
        assert_eq!(fs::read(path).unwrap(), b"data");
    }
}

// npm/cli 7acc3775 node-tar large-numbers.js and read-entry.js.
#[test]
fn binary_modes_are_bounded_before_masking() {
    let mut header = Header::new_ustar();
    let mut mode = [0xff; 8];
    mode[..2].copy_from_slice(&[0x80, 0x1f]);
    header.as_mut_bytes()[100..108].copy_from_slice(&mode);
    assert_eq!(modpkg_pacote::tar_mode(&header).unwrap(), Some(0o7777));
    let over = [0x80, 0x20, 0, 0, 0, 0, 1, 0xed];
    header.as_mut_bytes()[100..108].copy_from_slice(&over);
    assert!(modpkg_pacote::tar_mode(&header).is_err());
}

// Intentional difference from npm/cli 7acc3775 node-tar header.js:
// parseInt accepts the leading 0755, but a malformed numeral must not
// grant execute bits or replace an earlier member on Unix.
#[cfg(unix)]
#[test]
fn malformed_octal_mode_cannot_replace_an_existing_member() {
    use std::os::unix::fs::PermissionsExt;

    for field in [
        b"0755junk",
        b"755j\0\xff  ",
        b"0755 7  ",
        b"0755_644",
        b"+755junk",
        b"-755junk",
        b"\x0b755junk",
    ] {
        let mut tar = Builder::new(Vec::new());
        let mut header = Header::new_ustar();
        header.set_mode(0o644);
        header.set_size(4);
        tar.append_data(&mut header, "package/index.js", &b"keep"[..])
            .unwrap();
        header.as_mut_bytes()[100..108].copy_from_slice(field);
        header.set_cksum();
        tar.append(&header, &b"skip"[..]).unwrap();
        let root = tempfile::tempdir().unwrap();
        assert!(extract(&tar.into_inner().unwrap(), root.path()).is_err());
        let file = root.path().join("index.js");
        assert_eq!(fs::read(&file).unwrap(), b"keep");
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o111, 0);
    }
}

// A retained install must match the same node-tar mode interpretation as
// extraction, including the fallback for a nonnumeric ASCII mode.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn retained_install_uses_the_same_mode_defaults_as_extraction() {
    use modpkg_pacote::extracted::{VerifiedContent, matches_install};
    use modpkg_ssri::{Integrity, from_data};
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let dest = root.path().join("pkg");
    fs::create_dir(&dest).unwrap();
    fs::set_permissions(&dest, fs::Permissions::from_mode(0o755)).unwrap();
    let mut tar = Builder::new(Vec::new());
    let mut header = Header::new_ustar();
    header.set_path("package/index.js").unwrap();
    header.set_size(4);
    header.as_mut_bytes()[100..108].copy_from_slice(b"unknown ");
    header.set_cksum();
    tar.append(&header, &b"data"[..]).unwrap();
    let bytes = tar.into_inner().unwrap();
    extract(&bytes, &dest).unwrap();
    let hash = from_data(&bytes, "sha512").unwrap();
    let pin = Integrity::parse(&hash.to_string()).unwrap();
    let snapshot = || VerifiedContent::from_reader(&bytes[..], &pin, None).unwrap();
    let file = dest.join("index.js");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches_install(snapshot(), &dest).unwrap());
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    let err = matches_install(snapshot(), &dest).unwrap_err();
    assert_eq!(err.to_string(), "file permissions or links changed");
}

// npm/pacote v22.0.1 test/file.js "make bins executable". With a
// preloaded manifest, lib/fetcher.js checks bins before ignore renaming.
#[cfg(unix)]
#[test]
fn preloaded_file_bins_match_the_original_archive_name() {
    use EntryType::Regular;
    use modpkg_pacote::file::FileFetcher;
    use std::os::unix::fs::PermissionsExt;

    for (target, preloaded) in [(".gitignore", true), (".npmignore", false)] {
        let root = tempfile::tempdir().unwrap();
        let pkg = serde_json::json!({
            "name":"demo", "version":"1.0.0",
            "bin":{"cli":"./cli.js","extra":target}
        });
        let json = pkg.to_string();
        let bytes = archive(&[
            ("package/package.json", Regular, 0o644, json.as_bytes()),
            ("package/cli.js", Regular, 0o644, b"cli"),
            ("package/.gitignore", Regular, 0o644, b"ignore"),
        ]);
        let cache = root.path().join("cache");
        fs::write(root.path().join("pkg.tgz"), &bytes).unwrap();
        let source = FileFetcher::open(root.path(), "pkg.tgz", &cache, false).unwrap();
        for loaded in [false, true] {
            let dest = tempfile::tempdir().unwrap();
            if loaded {
                source.extract(dest.path()).unwrap();
            } else {
                modpkg_pacote::file::extract(&bytes, dest.path()).unwrap();
            }
            let executable = |name: &str| {
                let meta = dest.path().join(name).metadata().unwrap();
                meta.permissions().mode() & 0o100 != 0
            };
            assert!(executable("cli.js"));
            assert_eq!(executable(".npmignore"), loaded == preloaded);
            assert!(!dest.path().join(".gitignore").exists());
        }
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

#[test]
fn extract_into_existing_package() {
    use EntryType::*;
    let d = tempfile::tempdir().unwrap();
    let dest = d.path().join("weird");
    let modules = dest.join("node_modules");
    fs::create_dir_all(modules.join(".bin")).unwrap();
    fs::write(dest.join("package.json"),r#"{"name":"weird","version":"1.2.3","bundleDependencies":["foo"],"dependencies":{"foo":"*","bar":"*"}}"#).unwrap();
    for name in ["foo", "bar"] {
        fs::create_dir(modules.join(name)).unwrap();
        let pkg = serde_json::json!({"name":name,"version":"1.2.3","bin":name});
        fs::write(modules.join(name).join("package.json"), pkg.to_string()).unwrap();
        fs::write(modules.join(name).join("index.js"), name).unwrap();
        fs::write(modules.join(".bin").join(name), name).unwrap();
    }
    let mut entries = vec![
        (
            "package/package.json",
            Regular,
            0o644,
            &br#"{"name":"weird","version":"2.0.0"}"#[..],
        ),
        ("package/index.js", Regular, 0o644, b"data"),
        ("package/index-hardlink.js", Link, 0o644, b""),
        ("package/index-symlink.js", Symlink, 0o644, b""),
        ("package/.gitignore", Regular, 0o644, b"git"),
        ("package/lib/.gitignore", Regular, 0o644, b"git"),
        (
            "package/no-gitignore-here/.gitignore",
            Regular,
            0o644,
            b"only",
        ),
    ];
    let open = |entries: &[(&str, EntryType, u32, &[u8])]| {
        fs::write(d.path().join("weird.tgz"), archive(entries)).unwrap();
        modpkg_pacote::file::FileFetcher::open(
            d.path(),
            "weird.tgz",
            &d.path().join("cache"),
            false,
        )
        .unwrap()
    };
    let f = open(&entries);
    entries.push((
        "package/node_modules/bar/index.js",
        Regular,
        0o644,
        b"incoming",
    ));
    assert_eq!(
        open(&entries).replace_package(&dest).unwrap_err().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(modules.join("bar/index.js")).unwrap(), b"bar");
    assert!(modules.join("foo/package.json").is_file());
    f.replace_package(&dest).unwrap();
    for path in [
        "index-hardlink.js",
        "index-symlink.js",
        ".gitignore",
        "lib/.gitignore",
        "no-gitignore-here/.gitignore",
        "node_modules/foo",
        "node_modules/.bin/foo",
    ] {
        assert!(dest.join(path).symlink_metadata().is_err(), "{path}");
    }
    for path in [
        "no-gitignore-here/.npmignore",
        "node_modules/bar/package.json",
        "node_modules/bar/index.js",
        "node_modules/.bin/bar",
    ] {
        assert!(dest.join(path).is_file(), "{path}");
    }
    assert_eq!(fs::read(modules.join("bar/index.js")).unwrap(), b"bar");
}

#[cfg(unix)]
#[test]
fn existing_package_rejects_symlinked_modules() {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("old");
    let outside = tmp.path().join("outside");
    fs::create_dir(&dest).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(
        dest.join("package.json"),
        r#"{"name":"pkg","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(outside.join("keep"), "unchanged").unwrap();
    std::os::unix::fs::symlink(&outside, dest.join("node_modules")).unwrap();
    let bytes = archive(&[(
        "package/package.json",
        EntryType::Regular,
        0o644,
        br#"{"name":"pkg","version":"2.0.0"}"#,
    )]);
    fs::write(tmp.path().join("pkg.tgz"), bytes).unwrap();
    let package = modpkg_pacote::file::FileFetcher::open(
        tmp.path(),
        "pkg.tgz",
        &tmp.path().join("cache"),
        false,
    )
    .unwrap();
    assert!(package.replace_package(&dest).is_err());
    assert!(dest.join("node_modules").is_symlink());
    assert_eq!(
        fs::read_to_string(outside.join("keep")).unwrap(),
        "unchanged"
    );
    assert_eq!(
        fs::read_to_string(dest.join("package.json")).unwrap(),
        r#"{"name":"pkg","version":"1.0.0"}"#
    );
}

// npm/cli 7acc3775 pacote/lib/fetcher.js filter and node-tar parse.js:
// the declared payload is consumed even when the member is ignored.
#[test]
fn filtered_types_with_payloads_cannot_replace_a_file_or_hide_the_next_one() {
    for kind in [
        EntryType::Fifo,
        EntryType::Char,
        EntryType::Block,
        EntryType::Link,
        EntryType::Symlink,
    ] {
        let root = tempfile::tempdir().unwrap();
        let bytes = archive(&[
            ("package/index.js", EntryType::Regular, 0o644, b"keep"),
            ("package/index.js", kind, 0o644, &[b'x'; 513]),
            ("package/next", EntryType::Regular, 0o644, b"after"),
        ]);
        extract(&bytes, root.path()).unwrap();
        assert_eq!(fs::read(root.path().join("index.js")).unwrap(), b"keep");
        assert_eq!(fs::read(root.path().join("next")).unwrap(), b"after");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    }
}

#[test]
fn package_files_survive_filtered_special_entries() {
    let root = tempfile::tempdir().unwrap();
    let bytes = archive(&[
        ("package/pipe", EntryType::Fifo, 0o644, b""),
        ("package/index.js", EntryType::Regular, 0o644, b"keep"),
        ("package/index.js", EntryType::Char, 0o644, b""),
        ("package/dev/disk", EntryType::Block, 0o644, b""),
    ]);
    extract(&bytes, root.path()).unwrap();
    assert_eq!(fs::read(root.path().join("index.js")).unwrap(), b"keep");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}
