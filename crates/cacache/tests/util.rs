//! npm/cacache test/util/{cache-dir,tmp}.js.
use modpkg_cacache::util::{TAG_CONTENT, mkdir, temp_dir};
use std::fs;

#[test]
fn directory_tag_is_create_only() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache");
    mkdir(&cache).unwrap();
    let path = cache.join("CACHEDIR.TAG");
    assert_eq!(fs::read_to_string(&path).unwrap(), TAG_CONTENT);
    fs::write(&path, "existing tag").unwrap();
    mkdir(&cache).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "existing tag");
}

#[test]
fn temporary_directories_are_unique_and_disposed() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let first = temp_dir(cache, "").unwrap();
    let second = temp_dir(cache, "foo").unwrap();
    assert_ne!(first.path(), second.path());
    assert!(first.path().is_dir());
    assert_eq!(first.path().parent().unwrap(), cache.join("tmp"));
    let path = second.path().to_owned();
    assert!(
        path.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("foo")
    );
    fs::write(path.join("file"), "data").unwrap();
    drop(second);
    assert!(!path.exists());
    assert!(cache.join("tmp").is_dir());
    assert!(first.path().is_dir());
    assert!(temp_dir(cache, "../escape").is_err());
}

#[cfg(unix)]
#[test]
fn cache_mutations_reject_symlinked_parents() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let target = tempfile::tempdir().unwrap();
    for name in ["tmp", "content-v2", "index-v5"] {
        std::os::unix::fs::symlink(target.path(), cache.join(name)).unwrap();
    }
    assert!(temp_dir(cache, "").is_err());
    assert!(modpkg_cacache::write_data(cache, b"hello", &[], None, None).is_err());
    assert!(modpkg_cacache::entry_index::insert(cache, "key", None, Default::default()).is_err());
    assert!(modpkg_cacache::entry_index::delete(cache, "key", true).is_err());
    assert_eq!(target.path().read_dir().unwrap().count(), 0);
}
