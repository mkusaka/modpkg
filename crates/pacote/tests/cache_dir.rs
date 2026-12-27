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
