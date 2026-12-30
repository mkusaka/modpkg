//! npm/pacote test/util/cache-dir.js.
use modpkg_pacote::cache_dir::{cache_dir, resolve};
use std::path::Path;

#[test]
fn cache_directories() {
    assert!(cache_dir().cacache.ends_with("_cacache"));
    let home = Some(Path::new("/home/isaacs"));
    let uid = Some(69420);
    let app = "/%LOCALAPPDATA%";
    let pid = std::process::id();
    let fallback = format!("/tmp/npm-{pid}/.npm");
    for (win, home, local, id, want) in [
        (false, home, "", uid, "/home/isaacs/.npm"),
        (true, home, "", uid, "/home/isaacs/npm-cache"),
        (false, None, "", uid, "/tmp/npm-69420/.npm"),
        (true, None, "", uid, "/tmp/npm-69420/npm-cache"),
        (true, None, app, uid, "/%LOCALAPPDATA%/npm-cache"),
        (false, None, app, None, fallback.as_str()),
    ] {
        let dirs = resolve(
            win,
            home,
            Some(Path::new(local)),
            Path::new("/tmp"),
            id,
            pid,
        );
        assert_eq!(dirs.cacache, Path::new(want).join("_cacache"));
        assert_eq!(dirs.tufcache, Path::new(want).join("_tuf"));
    }
}

// npm/pacote v22.0.1 lib/util/cache-dir.js calls path.resolve on every
// cache root. Extend test/util/cache-dir.js with relative, absent paths.
#[test]
fn resolves_cache_roots_without_filesystem_lookups() {
    let cwd = std::env::current_dir().unwrap();
    let home = Some(Path::new("missing/../home"));
    let app = Some(Path::new("missing/../app"));
    let temp = Path::new("missing/../tmp");
    for (windows, home, local, uid, expected) in [
        (false, home, app, Some(1), "home/.npm"),
        (true, home, app, Some(1), "app/npm-cache"),
        (true, home, None, Some(1), "home/npm-cache"),
        (false, None, None, Some(0), "tmp/npm-0/.npm"),
        (true, None, None, None, "tmp/npm-42/npm-cache"),
    ] {
        let dirs = resolve(windows, home, local, temp, uid, 42);
        assert_eq!(dirs.cacache, cwd.join(expected).join("_cacache"));
        assert_eq!(dirs.tufcache, cwd.join(expected).join("_tuf"));
    }
    let root = Path::new("/../home/./user/..");
    let dirs = resolve(false, Some(root), None, temp, None, 42);
    assert_eq!(dirs.cacache, Path::new("/home/.npm/_cacache"));
    assert_eq!(dirs.tufcache, Path::new("/home/.npm/_tuf"));
}
