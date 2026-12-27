//! Unix-only npm doctor filesystem checks. Never descend into a symlink.
use super::checks::{Check, Report};
use modpkg_config::Config;
use rustix::fs::{Access, access};
use std::{io::ErrorKind, os::unix::fs::MetadataExt, path::Path};

pub(super) struct Local;

pub(super) trait Files {
    fn local_prefix(&self) -> Result<std::path::PathBuf, String> {
        super::super::prefix::local_prefix()
    }
    fn owned(&self, meta: &std::fs::Metadata) -> bool {
        meta.uid() == rustix::process::getuid().as_raw()
            && meta.gid() == rustix::process::getgid().as_raw()
    }
    fn access(&self, path: &Path, mask: Access) -> bool {
        access(path, mask).is_ok()
    }
    fn entries(&self, path: &Path) -> std::io::Result<Vec<std::path::PathBuf>> {
        path.read_dir()?
            .map(|file| file.map(|e| e.path()))
            .collect()
    }
    fn verify(&self, path: &Path) -> Result<modpkg_cacache::IndexStats, String> {
        verify(path)
    }
}
impl Files for Local {}

pub(super) fn run(
    report: &mut Report,
    cfg: &Config,
    prefix: &Path,
    permissions: bool,
    cache: bool,
    files: &dyn Files,
) -> Result<(), String> {
    let root = Path::new(cfg.get("cache").unwrap_or(".npm"));
    let read = Access::READ_OK;
    let rw = read | Access::WRITE_OK;
    let execute = Access::EXEC_OK;
    let mut check = |label: &str, p: &Path, own, mask, optional| {
        let result = check_files(report, p, own, mask, optional, files);
        report.record(&format!("Checking permissions on {label}"), result);
    };
    check(
        "cached files (this may take awhile)",
        root,
        true,
        read,
        false,
    );
    if permissions {
        let local = files.local_prefix()?.join("node_modules");
        check(
            "local node_modules (this may take awhile)",
            &local,
            true,
            rw,
            true,
        );
        check(
            "global node_modules (this may take awhile)",
            &prefix.join("lib/node_modules"),
            false,
            read,
            false,
        );
        if !local.is_symlink() {
            check(
                "local bin folder",
                &local.join(".bin"),
                false,
                rw | execute,
                true,
            );
        } else {
            check("local bin folder", &local, false, rw | execute, true);
        }
        check(
            "global bin folder",
            &prefix.join("bin"),
            false,
            execute,
            false,
        );
    }
    if cache {
        report.info("verifyCachedFiles Verifying the npm cache");
        let result = files
            .verify(&cfg.cache())
            .map(|stats| summary(report, stats));
        report.record("Verifying cache contents (this may take awhile)", result);
    }
    Ok(())
}

fn check_files(
    report: &Report,
    root: &Path,
    own: bool,
    mask: Access,
    optional: bool,
    files: &dyn Files,
) -> Check {
    let mut stack = vec![root.to_owned()];
    let mut failed = false;
    while let Some(path) = stack.pop() {
        let display = path.display();
        let meta = match path.symlink_metadata() {
            Ok(m) => m,
            Err(e) if optional && e.kind() == ErrorKind::NotFound => continue,
            Err(_) => {
                report.warn(&format!(
                    "checkFilesPermission error getting info for {display}"
                ));
                failed = true;
                continue;
            }
        };
        if own && !files.owned(&meta) {
            report.warn(&format!(
                "checkFilesPermission should be owner of {display}"
            ));
            failed = true;
        }
        if !meta.is_dir() && !meta.is_file() {
            continue;
        }
        if !files.access(&path, mask) {
            let labels = [
                (Access::READ_OK, "readable"),
                (Access::WRITE_OK, "writable"),
                (Access::EXEC_OK, "executable"),
            ]
            .into_iter()
            .filter_map(|(bit, label)| mask.contains(bit).then_some(label))
            .collect::<Vec<_>>()
            .join(", ");
            report.error(&format!(
                "checkFilesPermission Missing permissions on {display} (expect: {labels})"
            ));
            failed = true;
            continue;
        }
        if meta.is_dir() {
            match files.entries(&path) {
                Ok(entries) => stack.extend(entries),
                Err(_) => {
                    report.warn(&format!(
                        "checkFilesPermission error reading directory {display}"
                    ));
                    failed = true;
                }
            }
        }
    }
    if failed {
        let note = if own {
            " (should be owned by current user)"
        } else {
            ""
        };
        Err(format!(
            "Check the permissions of files in {}{note}",
            root.display()
        ))
    } else {
        Ok(String::new())
    }
}

fn verify(path: &Path) -> Result<modpkg_cacache::IndexStats, String> {
    if path.is_symlink() || path.parent().is_some_and(Path::is_symlink) {
        return Err("Invalid cache directory".into());
    }
    // As with mod cache verify, keep locked, unindexed tarballs.
    let stats = modpkg_cacache::verify(path).map_err(|e| e.to_string())?;
    let entries = modpkg_cacache::entry_index::ls(path).map_err(|e| e.to_string())?;
    let missing = entries
        .values()
        .filter(|e| {
            !e["integrity"]
                .as_str()
                .is_some_and(|sri| modpkg_cacache::probe(path, sri).is_ok_and(|r| r.is_some()))
        })
        .count();
    Ok(modpkg_cacache::IndexStats {
        reclaimed_count: stats.bad_content_count,
        missing_content: missing as u64,
        content: stats,
        ..Default::default()
    })
}
fn summary(report: &Report, stats: modpkg_cacache::IndexStats) -> String {
    let bad = stats.content.bad_content_count;
    let missing = stats.missing_content;
    let reclaimed = stats.reclaimed_count;
    if bad > 0 {
        report.warn(&format!(
            "verifyCachedFiles Corrupted content removed: {bad}"
        ));
    }
    if reclaimed > 0 {
        report.warn(&format!(
            "verifyCachedFiles Content garbage-collected: {reclaimed} ({} bytes)",
            stats.content.reclaimed_size
        ));
    }
    if missing > 0 {
        report.warn(&format!("verifyCachedFiles Missing content: {missing}"));
    }
    if (bad > 0 || reclaimed > 0 || missing > 0) && stats.rejected_entries >= missing {
        report.warn("verifyCachedFiles Cache issues have been fixed");
    }
    let values = serde_json::json!({"badContentCount":bad,"reclaimedCount":reclaimed,"missingContent":missing,"verifiedContent":stats.content.verified_content});
    report.info(&format!(
        "verifyCachedFiles Verification complete. Stats: {values:#}"
    ));
    format!("verified {} tarballs", stats.content.verified_content)
}
