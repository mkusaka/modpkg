//! Extra projections of npm/npm-package-arg lib/npa.js at e63b9418.
//! All resolutions are lexical and require no package, directory or network.
use modpkg_npm_package_arg::{Kind, npa};
use std::path::Path;

fn base() -> &'static Path {
    Path::new(if cfg!(windows) {
        r"C:\test\path"
    } else {
        "/test/path"
    })
}

#[test]
fn aliases_preserve_the_raw_request_and_trim_only_the_target_selector() {
    for (input, kind, selector, fetch) in [
        (
            "@tools/alias@npm:@org/pkg@^1.2 || ^2",
            Kind::Range,
            "^1.2 || ^2",
            "^1.2 || ^2",
        ),
        ("npm:@org/pkg@", Kind::Range, "*", "*"),
        (
            "alias@NPM:@org/pkg@ 1.2.3 ",
            Kind::Version,
            " 1.2.3 ",
            "1.2.3",
        ),
        ("alias@npm:@org/pkg@ next ", Kind::Tag, " next ", "next"),
        (
            "alias@npm:@org/pkg@~1.2.3-beta.2",
            Kind::Range,
            "~1.2.3-beta.2",
            "~1.2.3-beta.2",
        ),
    ] {
        let outer = npa(input, base()).unwrap();
        assert_eq!(outer.kind, Kind::Alias);
        assert_eq!(outer.raw, input);
        assert_eq!(outer.to_string(), input);
        assert_eq!(outer.registry, Some(true));
        assert_eq!(outer.save_spec, None);
        assert_eq!(outer.fetch_spec, None);
        if input.starts_with('@') {
            assert_eq!(outer.name.as_deref(), Some("@tools/alias"));
            assert_eq!(outer.scope.as_deref(), Some("@tools"));
            assert_eq!(outer.escaped_name.as_deref(), Some("@tools%2falias"));
        } else if input.starts_with("npm:") {
            assert_eq!(outer.name, None);
        } else {
            assert_eq!(outer.name.as_deref(), Some("alias"));
        }
        let target = outer.sub_spec.as_deref().unwrap();
        assert_eq!(target.name.as_deref(), Some("@org/pkg"));
        assert_eq!(target.scope.as_deref(), Some("@org"));
        assert_eq!(target.escaped_name.as_deref(), Some("@org%2fpkg"));
        assert_eq!(target.kind, kind);
        assert_eq!(target.registry, Some(true));
        assert_eq!(target.raw_spec, selector);
        assert_eq!(target.fetch_spec.as_deref(), Some(fetch));
        assert_eq!(target.to_string(), format!("@org/pkg@{fetch}"));
        let elsewhere = base().join("workspace");
        assert_eq!(outer.reparse(Some(&elsewhere)).unwrap().as_ref(), &outer);
    }
}

#[test]
fn home_paths_keep_the_tilde_and_normalize_interior_segments() {
    let home = std::env::home_dir().unwrap();
    for (input, saved, tail, kind) in [
        (
            "file:~/dir/./sub",
            "file:~/dir/sub",
            "dir/sub",
            Kind::Directory,
        ),
        ("file:~/dir/../lib", "file:~/lib", "lib", Kind::Directory),
        ("file:~/dir/..", "file:~/", "", Kind::Directory),
        ("file:~/dir/../lib/", "file:~/lib/", "lib", Kind::Directory),
        (
            "file:~/lib/./pkg.tar.zst",
            "file:~/lib/pkg.tar.zst",
            "lib/pkg.tar.zst",
            Kind::File,
        ),
        (
            "file:~/bin/cache/../pkg.tgz",
            "file:~/bin/pkg.tgz",
            "bin/pkg.tgz",
            Kind::File,
        ),
    ] {
        let parsed = npa(input, base()).unwrap();
        assert_eq!(parsed.kind, kind);
        assert_eq!(parsed.raw_spec, input);
        assert_eq!(parsed.save_spec.as_deref(), Some(saved));
        assert_eq!(
            Path::new(parsed.fetch_spec.as_deref().unwrap()),
            home.join(tail)
        );
        assert_eq!(npa(saved, base()).unwrap().fetch_spec, parsed.fetch_spec);
    }
}

#[test]
fn local_urls_and_relative_saves_use_native_path_rules() {
    // The Windows oracle uses path.win32 with C:\test\path as the current
    // directory as well as the explicit resolution base.
    for (input, posix, windows, saved_posix, saved_windows) in [
        (
            "file:../PATH/dep",
            "/test/PATH/dep",
            r"C:\test\PATH\dep",
            "file:../PATH/dep",
            "file:dep",
        ),
        (
            "file://local/share/pkg.tar.zst",
            "/local/share/pkg.tar.zst",
            r"C:\local\share\pkg.tar.zst",
            "file:/local/share/pkg.tar.zst",
            "file:C:/local/share/pkg.tar.zst",
        ),
        (
            "file:./lib #1/pkg%20.tgz",
            "/test/path/lib #1/pkg%20.tgz",
            r"C:\test\path\lib #1\pkg%20.tgz",
            "file:lib #1/pkg%20.tgz",
            "file:lib #1/pkg%20.tgz",
        ),
        (
            r"file:./lib\pkg.tgz",
            r"/test/path/lib\pkg.tgz",
            r"C:\test\path\lib\pkg.tgz",
            "file:lib/pkg.tgz",
            "file:lib/pkg.tgz",
        ),
        (
            "file://C:/dir/pkg.tgz",
            "/C:/dir/pkg.tgz",
            r"C:\dir\pkg.tgz",
            "file:/C:/dir/pkg.tgz",
            "file:C:/dir/pkg.tgz",
        ),
        (
            "file:///D:/dir/pkg.tgz",
            "/D:/dir/pkg.tgz",
            r"D:\dir\pkg.tgz",
            "file:/D:/dir/pkg.tgz",
            "file:D:/dir/pkg.tgz",
        ),
        (
            "file:/../src/pkg.tgz",
            "/test/src/pkg.tgz",
            r"C:\test\src\pkg.tgz",
            "file:../src/pkg.tgz",
            "file:../src/pkg.tgz",
        ),
    ] {
        let spec = npa(input, base()).unwrap();
        let (fetch, save) = if cfg!(windows) {
            (windows, saved_windows)
        } else {
            (posix, saved_posix)
        };
        assert_eq!(spec.fetch_spec.as_deref(), Some(fetch), "{input}");
        assert_eq!(spec.save_spec.as_deref(), Some(save), "{input}");
        assert_eq!(spec.base.as_deref(), Some(base()));
        let kind = if input.ends_with("dep") {
            Kind::Directory
        } else {
            Kind::File
        };
        assert_eq!(spec.kind, kind);
    }
}

#[cfg(windows)]
#[test]
fn canonical_drive_archive_round_trips_through_arborist_file_specs() {
    let path = r"\\?\D:\fixtures\mkdirp\-\mkdirp-1.0.2.tgz";
    let saved = "file://?/D:/fixtures/mkdirp/-/mkdirp-1.0.2.tgz";
    let spec = npa(&format!("file:{path}"), base()).unwrap();
    assert_eq!(spec.kind, Kind::File);
    assert_eq!(spec.fetch_spec.as_deref(), Some(path));
    assert_eq!(spec.save_spec.as_deref(), Some(saved));
    let restored = modpkg_npm_package_arg::resolve(Some("mkdirp"), saved, base()).unwrap();
    assert_eq!(restored.fetch_spec, spec.fetch_spec);
    assert_eq!(restored.save_spec, spec.save_spec);
    assert_eq!(restored.kind, Kind::File);
}

// npm-package-arg e63b9418 checks the URL pathname for the home shorthand
// after URL parsing removes leading current-directory components.
#[test]
fn leading_current_directories_preserve_home_resolution() {
    let home = std::env::home_dir().unwrap();
    for (input, saved, suffix) in [
        ("./~/pkg", "file:~/pkg", "pkg"),
        ("file:./~/pkg", "file:~/pkg", "pkg"),
        ("file:/./~/pkg", "file:~/pkg", "pkg"),
        ("file:././~/pkg", "file:~/pkg", "pkg"),
        ("file:./~", "file:~", ""),
        ("file:./~/pkg.tgz", "file:~/pkg.tgz", "pkg.tgz"),
    ] {
        let spec = npa(input, base()).unwrap();
        assert_eq!(spec.raw_spec, input);
        assert_eq!(spec.save_spec.as_deref(), Some(saved), "{input}");
        assert_eq!(
            Path::new(spec.fetch_spec.as_deref().unwrap()),
            home.join(suffix),
            "{input}"
        );
        assert_eq!(spec.fetch_spec, npa(saved, base()).unwrap().fetch_spec);
    }
    // A retained empty URL segment prevents the tilde from being the first segment.
    let ordinary = npa("file:.//~/pkg", base()).unwrap();
    assert_eq!(
        Path::new(ordinary.fetch_spec.as_deref().unwrap()),
        base().join("~").join("pkg")
    );
    assert_eq!(ordinary.save_spec.as_deref(), Some("file:~/pkg"));
}
