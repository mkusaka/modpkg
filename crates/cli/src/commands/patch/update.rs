//! npm/cli lib/commands/patch.js update and conflict finalization.
use super::*;
use modpkg_node_semver::{compare, satisfies, valid};
use serde_json::{Map, json};
use std::process::Command;
pub(super) const MARKER: &str = ".npm-patch-update.json";

pub(super) fn marker(edit: &Path, name: &str) -> Result<Option<String>, String> {
    let path = edit.join(MARKER);
    if path.is_symlink() {
        return Err("EPATCHBADMARKER: symbolic update marker".into());
    }
    let raw = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(msg(e)),
    };
    let data: Value =
        serde_json::from_slice(&raw).map_err(|_| "EPATCHBADMARKER: invalid update marker")?;
    if data["name"] != name {
        return Ok(None);
    }
    let Some(key) = data["removeKey"].as_str() else {
        return Ok(Some(String::new()));
    };
    let (prev, spec) = parse_selector(key);
    if prev != name || spec.and_then(valid).is_none() {
        return Ok(None);
    }
    Ok(Some(key.into()))
}

pub(super) fn remove_old(
    map: &mut Map<String, Value>,
    old: Option<&str>,
    new_key: &str,
) -> Result<Option<PathBuf>, String> {
    let Some(old) = old.filter(|s| !s.is_empty() && *s != new_key) else {
        return Ok(None);
    };
    let Some(path) = map.shift_remove(old) else {
        return Ok(None);
    };
    let path = patch_path(path.as_str().ok_or("EPATCHUNSAFE: invalid patch path")?)?;
    if map
        .values()
        .filter_map(Value::as_str)
        .any(|s| Path::new(s) == path)
    {
        return Ok(None);
    }
    Ok(Some(path))
}
pub(super) fn cleanup(path: Option<PathBuf>) {
    if let Some(path) = path
        && let Err(e) = fs::remove_file(&path)
        && e.kind() != io::ErrorKind::NotFound
    {
        eprintln!("mod warn patch could not remove {}: {e}", path.display());
    }
}

fn installed(name: &str) -> Option<BTreeSet<String>> {
    let tree = Arborist::new(".").load_virtual().ok()?;
    Some(
        tree.inventory
            .iter()
            .filter(|(loc, n)| {
                !loc.is_empty() && !n.is_top() && n.target.is_none() && n.name == name
            })
            .filter_map(|(_, n)| n.version.clone())
            .collect(),
    )
}

fn destination(
    name: &str,
    key: &str,
    to: Option<&str>,
    versions: Option<&BTreeSet<String>>,
) -> Result<String, String> {
    if let Some(to) = to {
        let v = valid(to)
            .ok_or_else(|| format!("EPATCHBADTO: --to \"{to}\" is not a valid version"))?;
        if versions.is_some_and(|all| !all.contains(&v)) {
            eprintln!(
                "mod warn patch {name}@{v} is not installed; bump the dependency and reinstall, or the next \"mod install\" will fail with EPATCHUNUSED."
            );
        }
        return Ok(v);
    }
    let all=versions.ok_or_else(||format!("EPATCHSTALE: could not read the lockfile for \"{name}\"; run \"mod install\" first or pass --to <new-version>"))?;
    let (_, range) = parse_selector(key);
    all.iter().filter(|v|range.is_none_or(|r|satisfies(v,r))).max_by(|a,b|compare(a,b).unwrap_or(std::cmp::Ordering::Equal)).cloned()
        .ok_or_else(||format!("EPATCHSTALE: no installed version matches the patch selector \"{key}\"; pass --to <new-version>"))
}

pub(super) fn run(
    input: &str,
    to: Option<&str>,
    edit: Option<String>,
    patches: &str,
    cfg: &Config,
) -> Result<(), String> {
    let mut pkg = PackageJson::load(Path::new("."))?;
    let target = npa(input, Path::new(".")).map_err(msg)?;
    let name = target.name.ok_or("EUSAGE: expected a package name")?;
    let missing = || format!("EPATCHNOTFOUND: no patch registered for {input}");
    let map = pkg
        .content
        .get("patchedDependencies")
        .and_then(Value::as_object)
        .ok_or_else(missing)?;
    let mut keys = map.keys().filter(|k| {
        let (n, s) = parse_selector(k);
        n == name && (matches!(target.raw_spec.as_str(), "" | "*") || s == Some(&target.raw_spec))
    });
    let key = keys.next().ok_or_else(missing)?.clone();
    if keys.next().is_some() {
        return Err(format!(
            "EPATCHAMBIGUOUS: multiple patches match \"{name}\"; specify a selector"
        ));
    }
    let path = map[&key].as_str().ok_or("EPATCHBASE: missing patch path")?;
    let base=Path::new(path).file_stem().and_then(|s|s.to_str()).and_then(|s|parse_selector(s).1).and_then(valid)
        .ok_or_else(||format!("EPATCHBASE: cannot determine the version \"{path}\" was authored against; rebase by hand"))?;
    let versions = installed(&name);
    let version = destination(&name, &key, to, versions.as_ref())?;
    let new_key = format!("{name}@{version}");
    if version == base {
        return Err(format!("EPATCHNOOP: the patch already targets {new_key}"));
    }
    if key != new_key && map.contains_key(&new_key) {
        return Err(format!(
            "EPATCHEXISTS: an entry already exists for {new_key}"
        ));
    }
    let file = patch_path(&format!("{patches}/{new_key}.patch"))?;
    let old = patch_path(path)?;
    with_workdir(
        cfg.get("loglevel") == Some("verbose"),
        |work| {
            let repo = work.join("repo");
            let new = work.join("new");
            fs::create_dir(&repo).map_err(msg)?;
            fs::create_dir(&new).map_err(msg)?;
            baseline(&name, &base, cfg, &repo)?;
            baseline(&name, &version, cfg, &new)?;
            let exact = parse_selector(&key).1.and_then(valid).is_some();
            if merge(&repo, &new, &old).map_err(msg)? {
                let remove_key = exact.then_some(&key);
                let dir = conflict(
                    edit,
                    &repo,
                    &new_key,
                    &json!({"name":name,"removeKey":remove_key}),
                )?;
                println!(
                    "Patch did not apply cleanly to {new_key}.\nResolve the conflicts in: {}\nWhen done, run: mod patch commit {}",
                    dir.display(),
                    dir.display()
                );
                return Ok(());
            }
            let diff = patch_diff::diff(&new, &repo).map_err(msg)?.diff;
            if diff.is_empty() {
                return Err(format!(
                    "EPATCHEMPTY: the patch no longer changes {new_key}"
                ));
            }
            let path = file.to_str().ok_or("Invalid path")?.replace('\\', "/");
            let map = pkg.content["patchedDependencies"].as_object_mut().unwrap();
            let orphan = register(map, &key, &new_key, &path, &name, versions.as_ref())?;
            fs::create_dir_all(file.parent().unwrap()).map_err(msg)?;
            super::super::install::stage(&path, &diff)?
                .persist_noclobber(&file)
                .map_err(msg)?;
            if let Err(e) = publish_mode(&pkg, cfg, true) {
                fs::remove_file(&file).map_err(|err| format!("EPATCHROLLBACK: {err} after {e}"))?;
                return Err(e);
            }
            cleanup(orphan);
            println!("Updated {key} -> {new_key} ({path})");
            Ok(())
        },
        |path| fs::remove_dir_all(path),
    )
}

fn register(
    map: &mut Map<String, Value>,
    key: &str,
    new_key: &str,
    path: &str,
    name: &str,
    versions: Option<&BTreeSet<String>>,
) -> Result<Option<PathBuf>, String> {
    let exact = parse_selector(key).1.and_then(valid).is_some();
    map.insert(new_key.to_owned(), json!(path));
    let drop_old = exact
        || versions.is_some_and(|all| {
            all.iter().all(|v| {
                match_selector(map.keys().map(String::as_str), name, v)
                    .is_ok_and(|winner| winner != Some(key))
            })
        });
    remove_old(map, drop_old.then_some(key), new_key)
}
// Git can hold temporary files briefly, especially on Windows. Preserve the
// operation result even after exhausting all cleanup attempts.
fn with_workdir(
    verbose: bool,
    action: impl FnOnce(&Path) -> Result<(), String>,
    mut remove: impl FnMut(&Path) -> io::Result<()>,
) -> Result<(), String> {
    let work = tempfile::Builder::new()
        .prefix("mod-patch-rebase-")
        .tempdir()
        .map_err(msg)?;
    let outcome = action(work.path());
    for retry in 0..=10 {
        match remove(work.path()) {
            Ok(()) => {
                let _ = work.keep();
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let _ = work.keep();
                break;
            }
            Err(e)
                if retry < 10
                    && matches!(
                        e.kind(),
                        io::ErrorKind::DirectoryNotEmpty
                            | io::ErrorKind::PermissionDenied
                            | io::ErrorKind::ResourceBusy
                    ) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(e) => {
                if verbose {
                    eprintln!(
                        "mod verbose patch could not remove {}: {e}",
                        work.path().display()
                    );
                }
                break;
            }
        }
    }
    outcome
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_name().eq_ignore_ascii_case(".git") {
            continue;
        }
        let dest = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            fs::create_dir(&dest)?;
            copy_tree(&entry.path(), &dest)?;
        } else if kind.is_file() {
            fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&dest)?;
            fs::copy(entry.path(), dest)?;
        } else {
            return Err(io::Error::other("EPATCHUNSAFE: unsupported entry"));
        }
    }
    Ok(())
}

fn conflict(
    edit: Option<String>,
    repo: &Path,
    key: &str,
    marker: &Value,
) -> Result<PathBuf, String> {
    let mut temp = None;
    let dir = if let Some(path) = edit {
        let path = std::path::absolute(path).map_err(msg)?;
        if path.is_symlink() {
            return Err("EPATCHUNSAFE: symbolic edit directory".into());
        }
        fs::create_dir_all(&path).map_err(msg)?;
        if fs::read_dir(&path).map_err(msg)?.next().is_some() {
            return Err("EEXIST: edit directory must be empty".into());
        }
        path
    } else {
        let tmp = tempfile::Builder::new()
            .prefix("mod-patch-")
            .tempdir()
            .map_err(msg)?;
        let path = tmp.path().join("package");
        fs::create_dir(&path).map_err(msg)?;
        fs::write(tmp.path().join(".mod-patch-edit"), key).map_err(msg)?;
        temp = Some(tmp);
        path
    };
    copy_tree(repo, &dir).map_err(msg)?;
    fs::write(dir.join(MARKER), format!("{marker}\n")).map_err(msg)?;
    if let Some(tmp) = temp {
        let _ = tmp.keep();
    }
    Ok(dir)
}

// No user Git configuration, templates or hooks in the disposable merge repository.
fn merge(repo: &Path, new: &Path, patch: &Path) -> io::Result<bool> {
    for file in fs::read_dir(repo)? {
        if file?.file_name().eq_ignore_ascii_case(".git") {
            return Err(io::Error::other(
                "EPATCHUNSAFE: unexpected repository metadata",
            ));
        }
    }
    let git = |args: &[&str]| -> io::Result<std::process::Output> {
        let mut cmd = Command::new("git");
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().to_ascii_uppercase().starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        cmd.current_dir(repo)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_ATTR_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=mod",
                "-c",
                "user.email=mod@example.invalid",
                "-c",
                "core.autocrlf=false",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "gc.auto=0",
                "-c",
                "maintenance.auto=false",
            ])
            .args(args)
            .output()
    };
    let check = |out: std::process::Output| {
        if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(io::Error::other(
                String::from_utf8_lossy(&out.stderr).into_owned(),
            ))
        }
    };
    let commit = |label: &str| -> io::Result<()> {
        check(git(&["add", "-Af"])?)?;
        check(git(&["commit", "-qm", label, "--allow-empty"])?)?;
        Ok(())
    };
    check(git(&["init", "--template=", "-q", "-b", "base"])?)?;
    commit("base")?;
    check(git(&["checkout", "-q", "-b", "theirs"])?)?;
    let diff =
        fs::read_to_string(patch).map_err(|e| io::Error::other(format!("EPATCHBASE: {e}")))?;
    modpkg_arborist::apply_patch_to_dir(repo, &diff).map_err(|e| {
        io::Error::other(format!(
            "EPATCHBASE: the existing patch no longer applies to its baseline; rebase by hand: {e}"
        ))
    })?;
    commit("theirs")?;
    check(git(&["checkout", "-q", "-b", "ours", "base"])?)?;
    check(git(&["rm", "-rqf", "."])?)?;
    copy_tree(new, repo)?;
    commit("ours")?;
    let out = git(&["merge", "--no-edit", "theirs"])?;
    if !out.status.success() && !check(git(&["ls-files", "--unmerged"])?)?.is_empty() {
        return Ok(true);
    }
    check(out)?;
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleanup_failure() {
        for drift in [true, false] {
            let mut attempts = 0;
            let mut selectors = json!({"foo@1.0.0":"patches/foo@1.0.0.patch"});
            let result = with_workdir(
                false,
                |work| {
                    let base = work.join("repo");
                    let fresh = work.join("new");
                    let patch = work.join("fix.patch");
                    fs::create_dir(&base).unwrap();
                    fs::create_dir(&fresh).unwrap();
                    fs::write(
                        base.join("index.js"),
                        if drift { "wrong\n" } else { "a\nb\nc\n" },
                    )
                    .unwrap();
                    fs::write(fresh.join("index.js"), "a\nb\nCC\n").unwrap();
                    fs::write(
                        &patch,
                        "--- a/index.js\n+++ b/index.js\n@@ -1 +1 @@\n-a\n+AA\n",
                    )
                    .unwrap();
                    assert!(!merge(&base, &fresh, &patch).map_err(msg)?);
                    assert_eq!(
                        fs::read_to_string(base.join("index.js")).unwrap(),
                        "AA\nb\nCC\n"
                    );
                    register(
                        selectors.as_object_mut().unwrap(),
                        "foo@1.0.0",
                        "foo@2.0.0",
                        "patches/foo@2.0.0.patch",
                        "foo",
                        None,
                    )?;
                    Ok(())
                },
                |_| {
                    attempts += 1;
                    Err(io::ErrorKind::DirectoryNotEmpty.into())
                },
            );
            assert_eq!(attempts, 11);
            if drift {
                assert!(result.unwrap_err().contains("EPATCHBASE"));
                assert_eq!(selectors, json!({"foo@1.0.0":"patches/foo@1.0.0.patch"}));
            } else {
                result.unwrap();
                assert_eq!(selectors, json!({"foo@2.0.0":"patches/foo@2.0.0.patch"}));
            }
        }
    }
}
