//! Filesystem-backed prepare steps from @npmcli/package-json/lib/normalize.js.
//! Only read package metadata. Do not evaluate index.js or execute lifecycle scripts.
use crate::{PackageJson, parse};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};
use walkdir::WalkDir;

const SYNC: &[&str] = &[
    "_attributes",
    "_id",
    "bundledDependencies",
    "bundleDependencies",
    "bundleDependenciesDeleteFalse",
    "overrides",
    "scriptpath",
    "normalizeData",
];

fn local(root: &Path, path: &Path) -> Option<PathBuf> {
    local_entry(root, path).map(|(path, _)| path)
}

fn local_file(root: &Path, name: &str) -> Option<PathBuf> {
    let (path, kind) = local_entry(root, Path::new(name))?;
    kind?.is_file().then_some(path)
}

// Reuse the symlink check's file type for document and revision reads.
// An empty path denotes the package directory, never a regular file.
fn local_entry(root: &Path, path: &Path) -> Option<(PathBuf, Option<fs::FileType>)> {
    let mut kind = None;
    let mut current = root.to_owned();
    for component in path.components() {
        match component {
            Component::CurDir => continue,
            Component::Normal(name) => current.push(name),
            _ => return None,
        }
        let ty = current.symlink_metadata().ok()?.file_type();
        if ty.is_symlink() {
            return None;
        }
        kind = Some(ty);
    }
    Some((current, kind))
}

pub(super) fn warn_bin_refs(
    root: &Path,
    data: &Value,
    id: &str,
    mut warn: impl FnMut(&str, String),
) {
    let Some(bins) = data["bin"].as_object() else {
        return;
    };
    // All callers run normalize_bin first. It already orders integer
    // keys before named commands, including after basename changes.
    for target in bins.values().filter_map(Value::as_str) {
        // A directories.bin glob may also return directories.
        // binRefs only reports missing paths and never executes them.
        if local(root, Path::new(target)).is_none() {
            warn(id, format!("No bin file found at {target}"));
        }
    }
}

// npm/package-json v8.0.0 test/prepare.js "missing" and normalize.js
// binRefs visit each key in for-in order, even if targets repeat.
#[test]
fn bin_refs_follow_normalized_numeric_names_and_keep_duplicate_targets() {
    let tmp = tempfile::tempdir().unwrap();
    let mut data = json!({
        "bin":{"foo":"./shared","10":"ten","dir/2":"two","other":"shared"}
    });
    crate::normalize::normalize_bin(&mut data, None, None).unwrap();
    let mut logs = Vec::new();
    warn_bin_refs(tmp.path(), &data, "pkg@", |_, msg| logs.push(msg));
    assert_eq!(
        logs,
        [
            "No bin file found at two",
            "No bin file found at ten",
            "No bin file found at shared",
            "No bin file found at shared",
        ]
    );
}

// npm/package-json v8.0.0 lib/normalize.js reads AUTHORS as UTF-8.
// Retain the native regular-file requirement for both document readers.
#[test]
fn local_document_probes_reject_directories_and_keep_encoding_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("dir")).unwrap();
    fs::write(root.join("AUTHORS"), b"X\xff").unwrap();
    for name in ["", ".", "dir", "absent"] {
        assert!(local_file(root, name).is_none());
    }
    assert_eq!(read_doc(root, "AUTHORS").as_deref(), Some("X\u{fffd}"));
    assert!(read(root, "AUTHORS").is_none());
}

// fs.readFile(..., 'utf8') replaces malformed bytes in documentation.
// Keep Git references and fallback manifest comments strict.
fn read_doc(root: &Path, path: &str) -> Option<String> {
    let path = local_file(root, path)?;
    let bytes = fs::read(path).ok()?;
    let text = String::from_utf8(bytes)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    Some(text)
}

fn read(root: &Path, path: &str) -> Option<String> {
    let path = local_file(root, path)?;
    fs::read_to_string(path).ok()
}

pub(super) fn relative(value: &str) -> String {
    let mut path = String::with_capacity(value.len());
    for part in value.split(['/', '\\', ':']) {
        match part {
            "" | "." => (),
            ".." => path.truncate(path.rfind('/').unwrap_or(0)),
            _ => {
                if !path.is_empty() {
                    path.push('/');
                }
                path.push_str(part);
            }
        }
    }
    path
}

// secureAndUnixifyPath preserves a final separator on nonempty targets.
// Keys use relative() directly because path.basename strips that slash.
pub(super) fn relative_target(raw: &str) -> String {
    let mut target = relative(raw);
    if !target.is_empty() && raw.ends_with(['/', '\\', ':']) {
        target.push('/');
    }
    target
}

// npm/package-json v8.0.0 lib/normalize.js secureAndUnixifyPath.
// The calling normalization step restores a trailing slash when needed.
#[test]
fn relative_components_use_all_package_json_separators() {
    for (raw, path) in [
        ("bin:tools:../x", "bin/x"),
        (r"C:\bin\..\tool", "C/tool"),
        ("../a/../../b", "b"),
        ("foo:..:..", ""),
        ("./foo/.../bar", "foo/.../bar"),
        ("日本語:bin:../cli", "日本語/cli"),
    ] {
        assert_eq!(relative(raw), path, "{raw}");
    }
}

// PackageJson.fromComment uses multiline JavaScript anchors. Keep line
// terminators in the JSON itself, including literal U+2028 inside strings.
fn comment(text: &str) -> Option<Value> {
    use crate::normalize::js_space;

    const EOL: [char; 4] = ['\n', '\r', '\u{2028}', '\u{2029}'];
    let mut lines = text.split_inclusive(EOL);
    let first = lines.find_map(|line| {
        let rest = line.strip_prefix("/**package")?;
        rest.strip_prefix(js_space)
    })?;
    let mut body = String::new();
    let mut blank_start = 0;
    for line in std::iter::once(first).chain(lines) {
        let last = line.trim_end_matches(EOL).strip_suffix("**/");
        let part = last.unwrap_or(line);
        let trimmed = part.trim_start_matches(js_space);
        if let Some(content) = trimmed.strip_prefix('*') {
            // /^\s*\*/mg can span preceding whitespace-only lines.
            // Keep them until a star actually completes the match.
            body.truncate(blank_start);
            body.push_str(content);
        } else {
            body.push_str(part);
        }
        if !trimmed.is_empty() {
            blank_start = body.len();
        }
        if last.is_some() {
            return parse(&body).ok();
        }
    }
    None
}

// Do not copy arbitrary file contents into metadata via a malformed HEAD.
fn revision(raw: &str) -> Option<String> {
    let value = raw.trim_matches(crate::normalize::js_space);
    (!value.is_empty() && value.len() <= 64 && value.bytes().all(|b| b.is_ascii_alphanumeric()))
        .then(|| value.into())
}

fn head(root: &Path, boundary: &Path) -> Option<String> {
    for dir in root.ancestors().take_while(|d| d.starts_with(boundary)) {
        let Some(git) = local(dir, Path::new(".git")) else {
            continue;
        };
        let raw = read(&git, "HEAD")?;
        let Some(reference) = raw.strip_prefix("ref: ") else {
            return revision(&raw);
        };
        let reference = reference.trim_matches(crate::normalize::js_space);
        if !reference.starts_with("refs/")
            && (reference.contains(['/', '\\', ':']) || reference.eq_ignore_ascii_case("config"))
        {
            return None;
        }
        if let Some(value) = read(&git, reference) {
            let target = value.strip_prefix("ref: ").unwrap_or(&value);
            let target = target.trim_matches(crate::normalize::js_space);
            // An empty loose ref still permits a packed-refs lookup.
            if !target.is_empty() {
                return revision(target);
            }
        }
        // normalize.js splits only on LF. Its anchored (.+) cannot
        // consume a CR or Unicode line terminator in a packed record.
        let refs = read(&git, "packed-refs")?;
        return refs.split('\n').find_map(|line| {
            let (sha, key) = line.split_once(' ')?;
            (!key.is_empty()
                && !key.contains(['\r', '\u{2028}', '\u{2029}'])
                && key.trim_matches(crate::normalize::js_space) == reference
                && sha.len() == 40
                && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
            .then(|| sha.into())
        });
    }
    None
}

fn manual_pages(
    root: &Path,
    data: &mut Value,
    mut changes: Option<&mut Vec<String>>,
) -> Result<(), String> {
    let mut pages = Vec::new();
    let declared = crate::normalize::present(&data["man"])
        || crate::normalize::present(&data["directories"]["man"]);
    if let Some(value) = data.get("man").filter(|v| crate::normalize::present(v)) {
        for item in value
            .as_array()
            .map_or_else(|| std::slice::from_ref(value), Vec::as_slice)
        {
            let Some(name) = item.as_str() else {
                if let Some(log) = changes.as_deref_mut() {
                    let label = if item.is_null() {
                        "null".into()
                    } else {
                        crate::normalize::field_label(item)?
                    };
                    log.push(format!(r#"removed invalid "man [{label}]""#));
                }
                continue;
            };
            // normalizePackageMan keeps each string, even a reference
            // normalized to the empty string by secureAndUnixifyPath.
            pages.push(relative_target(name));
        }
    } else if crate::normalize::present(&data["directories"]["man"]) {
        let raw = data["directories"]["man"]
            .as_str()
            .ok_or("ref.replace is not a function")?;
        let dir = relative(raw);
        // A literal current directory is an explicit request to scan the
        // package root. Keep rejecting paths rebased to empty by traversal.
        if (!dir.is_empty() || Path::new(raw) == Path::new("."))
            && let Some(path) = local(root, Path::new(&dir)).filter(|p| p.is_dir())
        {
            // glob processes a directory's matches before descending.
            // path-scurry prepends each child, reversing sibling order.
            for file in WalkDir::new(path)
                .sort_by(|a, b| b.file_name().cmp(a.file_name()))
                .into_iter()
                .filter_entry(|entry| {
                    entry.depth() == 0 || !entry.file_name().to_string_lossy().starts_with('.')
                })
                .flatten()
            {
                if file.depth() > 0
                    && (file.file_type().is_file() || file.file_type().is_dir())
                    && file
                        .path()
                        .extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_digit())
                    && let Ok(path) = file.path().strip_prefix(root)
                {
                    pages.push(path.to_string_lossy().into_owned());
                }
            }
            // glob includes matching directories. normalizePackageMan only
            // converts ':' and '\\' to separators after glob ordering.
            pages.sort_by_cached_key(|name| Path::new(name).components().count());
            for page in &mut pages {
                if page.contains([':', '\\']) {
                    *page = relative(page);
                }
            }
        }
    }
    if pages.is_empty() {
        if declared && let Some(log) = changes {
            log.push(r#"empty "man" was removed"#.into());
        }
        data.as_object_mut().unwrap().shift_remove("man");
    } else {
        data["man"] = Value::Array(pages.into_iter().map(Value::String).collect());
    }
    Ok(())
}

fn fill_types(root: &Path, data: &mut Value) -> Result<(), String> {
    let main = match &data["main"] {
        Value::Null | Value::Bool(false) => "index.js",
        Value::Number(n) if n.as_f64() == Some(0.0) => "index.js",
        Value::String(s) if s.is_empty() => "index.js",
        Value::String(s) => s,
        _ => return Err(r#"The "main" attribute must be of type string."#.into()),
    };
    if data.get("types").is_none() && data.get("typings").is_none() {
        // Node joins dirname and basename before checking the sidecar.
        // Cancel local dot segments lexically, without following any link
        // or permitting an absolute path or an escape above the package.
        let mut path = PathBuf::new();
        for part in Path::new(main).components() {
            match part {
                Component::CurDir => continue,
                Component::Normal(name) => path.push(name),
                Component::ParentDir if path.pop() => continue,
                _ => return Ok(()),
            }
        }
        // Node takes extname from the original basename, not a dotted
        // parent exposed by joining a final "." or ".." component.
        let basename = main
            .trim_end_matches(std::path::is_separator)
            .rsplit(std::path::is_separator)
            .next();
        let mut dot = matches!(basename, Some("." | ".."));
        // Removing the extension can itself expose a dot segment. Node
        // joins that stem before it appends the declaration suffix.
        let stem = basename.and_then(|s| s.rsplit_once('.'));
        if !dot && matches!(stem, Some(("." | "..", _))) {
            path.pop();
            if matches!(stem, Some(("..", _))) && !path.pop() {
                return Ok(());
            }
            dot = true;
        }
        if dot {
            if path.as_os_str().is_empty() {
                path.push("..d.ts");
            } else {
                path.as_mut_os_string().push(".d.ts");
            }
        } else if !path.set_extension("d.ts") {
            return Ok(());
        }
        // fs.access checks existence, not the entry type. local already
        // checks every component and rejects symlink traversal.
        if local(root, &path).is_some() {
            // fillTypes splits only on path.sep. On POSIX a colon or a
            // backslash may be part of the filename we just checked.
            let name = path.to_string_lossy();
            #[cfg(windows)]
            let name = name.replace('\\', "/");
            data["types"] = format!("./{name}").into();
        }
    }
    Ok(())
}

fn is_gyp(name: &str) -> bool {
    let nocase = cfg!(any(windows, target_os = "macos"));
    !name.starts_with('.')
        && name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext == "gyp" || nocase && ext.eq_ignore_ascii_case("gyp"))
}

// npm/package-json v8.0.0 test/prepare.js "gypfile". The *.gyp glob
// inherits path-scurry's default nocase on Windows and macOS.
#[test]
fn mixed_case_gyp_discovery_uses_native_glob_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in [".hidden.GYP", "file.gypp", "demo.gyp.js"] {
        fs::write(root.join(name), "").unwrap();
    }
    assert!(preparation_files(root, true, false).unwrap().is_empty());
    fs::write(root.join("addon.GyP"), "").unwrap();
    let files = preparation_files(root, true, false).unwrap();
    let mut data = json!({});
    infer_gypfile(&mut data, &files, None);
    if cfg!(any(windows, target_os = "macos")) {
        assert_eq!(data["gypfile"], true);
        assert_eq!(data["scripts"]["install"], "node-gyp rebuild");
    } else {
        assert_eq!(data, json!({}));
    }
}

fn is_readme(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or_default();
    base.eq_ignore_ascii_case("README")
}

fn needs_gyp_probe(data: &Value) -> bool {
    !crate::normalize::present(&data["scripts"]["install"])
        && !crate::normalize::present(&data["scripts"]["preinstall"])
        && data["gypfile"] != false
}

fn preparation_files(root: &Path, gyp: bool, readme: bool) -> Result<Vec<String>, String> {
    if !gyp && !readme {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(root).map_err(|e| e.to_string())?.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if (gyp && is_gyp(&name) || readme && is_readme(&name))
            && entry.file_type().is_ok_and(|t| t.is_file())
        {
            files.push(name);
            if !readme {
                break;
            }
        }
    }
    files.sort();
    Ok(files)
}

// npm/package-json v8.0.0 lib/normalize.js asyncSteps calls glob only
// when gypfile or readme discovery actually needs the directory listing.
#[test]
fn disabled_probes_do_not_require_a_directory_listing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("missing");
    for pkg in [
        json!({"gypfile":false}),
        json!({"scripts":{"install":"custom"}}),
        json!({"scripts":{"preinstall":"custom"}}),
    ] {
        let files = preparation_files(&root, needs_gyp_probe(&pkg), false).unwrap();
        assert!(files.is_empty());
    }
    assert!(preparation_files(&root, true, false).is_err());
    assert!(preparation_files(&root, false, true).is_err());
}

// npm/package-json v8.0.0 asyncSteps probes "*.gyp" and
// "{README,README.*}" independently and ignores directory entries here.
#[test]
fn preparation_retains_only_files_used_by_selected_steps() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in ["x.gyp", ".x.gyp", "rEaDmE.md", "readmeX", "index.js"] {
        fs::write(root.join(name), "").unwrap();
    }
    fs::create_dir(root.join("README.txt")).unwrap();
    let files = |gyp, readme| preparation_files(root, gyp, readme).unwrap();
    assert_eq!(files(false, true), ["rEaDmE.md"]);
    assert_eq!(files(true, false), ["x.gyp"]);
    assert_eq!(files(true, true), ["rEaDmE.md", "x.gyp"]);
}

fn infer_gypfile(data: &mut Value, files: &[String], changes: Option<&mut Vec<String>>) {
    if files.iter().any(|name| is_gyp(name)) {
        // asyncSteps uses data.scripts || {}. Named properties on
        // arrays or truthy primitives are absent from their JSON output.
        if !crate::normalize::present(&data["scripts"]) {
            data["scripts"] = json!({});
        }
        if let Some(scripts) = data["scripts"].as_object_mut() {
            scripts.insert("install".into(), "node-gyp rebuild".into());
        }
        data["gypfile"] = true.into();
        if let Some(log) = changes {
            log.push(r#""scripts.install" was set to "node-gyp rebuild""#.into());
            log.push(r#""gypfile" was set to "true""#.into());
        }
    }
}

fn author_line(line: &str) -> Option<Value> {
    // After CRLF/LF splitting, /^\s*#.*$/ still cannot cross a lone
    // carriage return or a Unicode line separator after the hash.
    let text = line.trim_start_matches(crate::normalize::js_space);
    if text.starts_with('#') && !text.contains(['\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    let text = text.trim_end_matches(crate::normalize::js_space);
    (!text.is_empty()).then(|| Value::from(text))
}

// npm/package-json v8.0.0 lib/normalize.js gitHead starts at the
// package directory. The native boundary still limits ancestor lookup.
#[test]
fn identical_prepare_paths_keep_git_lookup_local() {
    let tmp = tempfile::tempdir().unwrap();
    let parent = tmp.path();
    let dir = parent.join("pkg");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("package.json"), "{}").unwrap();
    fs::create_dir(parent.join(".git")).unwrap();
    let sha = "1234567890abcdef1234567890abcdef12345678";
    fs::write(parent.join(".git/HEAD"), sha).unwrap();
    let fields = ["gitHead"];
    let steps = Some(fields.as_slice());
    let local = PackageJson::prepare_with_steps(&dir, &dir, steps, |_, _| {}).unwrap();
    assert!(local.content.get("gitHead").is_none());
    let nested = PackageJson::prepare_with_steps(&dir, parent, steps, |_, _| {}).unwrap();
    assert_eq!(nested.content["gitHead"], sha);
}

fn readme_file(files: &[String]) -> Option<&String> {
    let mut fallback = None;
    // glob's path-scurry prepends each directory entry. With our sorted
    // package listing, reverse traversal gives README.md precedence over
    // README.markdown and README.en.md. The last bare fallback still wins.
    for name in files.iter().rev() {
        if !is_readme(name) {
            continue;
        }
        if let Some((_, suffix)) = name.rsplit_once('.') {
            // normalize.js /\.m?a?r?k?d?o?w?n?$/i permits any subsequence
            // of "markdown", including the final extension of README.en.md.
            let mut letters = b"markdown".iter();
            if suffix
                .bytes()
                .all(|b| letters.any(|letter| letter.eq_ignore_ascii_case(&b)))
            {
                return Some(name);
            }
        }
        // The glob ignores case, but the fallback uses endsWith('README').
        if name.ends_with("README") {
            fallback = Some(name);
        }
    }
    fallback
}

// npm/package-json v8.0.0 normalize.js readme and normalizeData
// use an existing README in preference to the package directory.
#[test]
fn init_description_prefers_an_existing_readme_without_reloading_it() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("README.md"), "on disk").unwrap();
    let mut pkg = PackageJson::create(tmp.path());
    pkg.content = json!({"readme":"# Title\n\nin memory\n\nsecond paragraph"});
    pkg.infer_init_metadata(tmp.path()).unwrap();
    assert_eq!(pkg.content["description"], "in memory");
    pkg.content = json!({"readme":""});
    pkg.infer_init_metadata(tmp.path()).unwrap();
    assert_eq!(pkg.content["description"], "on disk");
}

// PackageJson.load(path, true) tries the index comment on a read
// failure, including a directory named package.json. Keep regular-file
// permission and parsing errors, and never follow a directory symlink.
fn can_read_index(dir: &Path, error: &str) -> bool {
    error.starts_with("ENOENT:")
        || dir
            .join("package.json")
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_dir())
}

impl PackageJson {
    /// npm pkg fix can read a legacy package comment, but that metadata
    /// is detached. Never execute index.js or turn it into a manifest.
    pub fn load_for_fix(dir: &Path) -> Result<Self, String> {
        match Self::load(dir) {
            Err(error) if can_read_index(dir, &error) => {
                let data = read(dir, "index.js")
                    .and_then(|text| comment(&text))
                    .ok_or(error)?;
                Self::from_content(data)
            }
            result => result,
        }
    }

    /// Infer fields from the edited manifest before npm init saves it.
    /// Do not reload stale package.json data or persist README contents.
    pub fn infer_init_metadata(&mut self, root: &Path) -> Result<(), String> {
        let data = &mut self.content;
        let gyp = needs_gyp_probe(data);
        let describe = data["description"].as_str().is_none_or(str::is_empty);
        let readme = describe && !crate::normalize::present(&data["readme"]);
        let files = preparation_files(root, gyp, readme)?;
        if gyp {
            infer_gypfile(data, &files, None);
        }
        fill_types(root, data)?;
        if describe {
            // A truthy non-string bypasses the default-input.js prompt, so
            // fixDescriptionField has no empty prompt answer to restore.
            let invalid = crate::normalize::present(&data["description"]);
            if invalid && let Some(fields) = data.as_object_mut() {
                fields.shift_remove("description");
            }
            let from_disk;
            let text = if readme {
                from_disk = readme_file(&files).and_then(|name| read_doc(root, name));
                from_disk.as_deref()
            } else {
                let source = data["readme"]
                    .as_str()
                    .ok_or("description.trim is not a function")?;
                Some(source)
            };
            if let Some(text) = text.filter(|s| *s != "ERROR: No README data found!") {
                let description = crate::normalize::description(text);
                if !invalid || !description.is_empty() {
                    data["description"] = description.into();
                }
            }
        }
        if let Some(fields) = data.as_object_mut() {
            crate::normalize::normalize_keywords(fields, None)?;
            crate::normalize::normalize_people(fields)?;
        }
        Ok(())
    }

    /// Limit Git metadata discovery to the current package by default.
    pub fn prepare(dir: &Path) -> Result<Self, String> {
        Self::prepare_in(dir, dir, &mut Vec::new())
    }
    pub fn prepare_in(
        dir: &Path,
        boundary: &Path,
        warnings: &mut Vec<String>,
    ) -> Result<Self, String> {
        Self::prepare_with_log(dir, boundary, |_, message| warnings.push(message))
    }

    /// Report missing binaries with the package identity used by npm.
    pub fn prepare_with_log(
        dir: &Path,
        boundary: &Path,
        warn: impl FnMut(&str, String),
    ) -> Result<Self, String> {
        Self::prepare_with_steps(dir, boundary, None, warn)
    }

    /// Select normalize.js preparation steps. An empty list loads the
    /// manifest without editing it, while None selects all default steps.
    pub fn prepare_with_steps(
        dir: &Path,
        boundary: &Path,
        steps: Option<&[&str]>,
        warn: impl FnMut(&str, String),
    ) -> Result<Self, String> {
        Self::prepare_with_changes(dir, boundary, steps, None, warn)
    }

    /// Report filesystem changes before synchronous normalization changes.
    /// Missing binaries and builtin names are warnings, not manifest edits.
    pub fn prepare_with_changes(
        dir: &Path,
        boundary: &Path,
        steps: Option<&[&str]>,
        mut changes: Option<&mut Vec<String>>,
        mut warn: impl FnMut(&str, String),
    ) -> Result<Self, String> {
        let enabled = |key: &str| steps.is_none_or(|names| names.contains(&key));
        let root = dir
            .canonicalize()
            .map_err(|e| format!("Could not read package.json: {e}"))?;
        // prepare(dir) supplies the package directory as its own
        // boundary. Reuse the resolved root only for identical inputs.
        let resolved;
        let boundary = if dir.as_os_str() == boundary.as_os_str() {
            root.as_path()
        } else {
            resolved = boundary.canonicalize().map_err(|e| e.to_string())?;
            resolved.as_path()
        };
        if !root.starts_with(boundary) {
            return Err("Package outside project".into());
        }
        if root.join("package.json").is_symlink() {
            return Err("Refusing symlinked package.json".into());
        }
        let mut pkg = match Self::load(&root) {
            Ok(pkg) => pkg,
            Err(error) if can_read_index(&root, &error) => {
                let value = read(&root, "index.js")
                    .and_then(|text| comment(&text))
                    .ok_or(error)?;
                let mut pkg = Self::create(&root);
                pkg.content = value;
                pkg
            }
            Err(error) => return Err(error),
        };
        let id = crate::normalize::package_id(&pkg.content)?;
        // npm reads AUTHORS and README before normalizeData parses people
        // and derives a description. Selected filesystem steps alone leave
        // contributor lines as strings.
        let data = &mut pkg.content;
        // Inspect the original install hooks before script cleanup.
        let gyp = enabled("gypfile") && needs_gyp_probe(data);
        let readme = enabled("readme") && !crate::normalize::present(&data["readme"]);
        let files = preparation_files(&root, gyp, readme)?;
        if gyp {
            infer_gypfile(data, &files, changes.as_deref_mut());
        }
        if enabled("authors")
            && !crate::normalize::present(&data["contributors"])
            && let Some(authors) = read_doc(&root, "AUTHORS")
        {
            let names = authors.lines().filter_map(author_line).collect();
            data["contributors"] = Value::Array(names);
            if let Some(log) = changes.as_deref_mut() {
                log.push(
                    r#""contributors" was auto-populated with the contents of the "AUTHORS" file"#
                        .into(),
                );
            }
        }
        if readme {
            if let Some(name) = readme_file(&files)
                && let Some(text) = read_doc(&root, name)
            {
                data["readme"] = text.into();
                data["readmeFilename"] = name.clone().into();
                if let Some(log) = changes.as_deref_mut() {
                    log.push(format!(r#""readme" was set to the contents of {name}"#));
                    log.push(format!(r#""readmeFilename" was set to {name}"#));
                }
            }
            if !crate::normalize::present(&data["readme"]) {
                data["readme"] = "ERROR: No README data found!".into();
            }
        }
        if enabled("mans") {
            manual_pages(&root, data, changes.as_deref_mut())?;
        }
        if enabled("binDir") || enabled("bin") || enabled("binRefs") {
            // Only binDir enables directory expansion. binRefs also
            // normalizes declared targets before checking for missing files.
            let directory = enabled("binDir").then_some(root.as_path());
            crate::normalize::normalize_bin(data, directory, changes.as_deref_mut())?;
        }
        let data = &mut pkg.content;
        if enabled("gitHead")
            && !crate::normalize::present(&data["gitHead"])
            && let Some(sha) = head(&root, boundary).filter(|s| !s.is_empty())
        {
            data["gitHead"] = sha.into();
        }
        if enabled("fillTypes") {
            fill_types(&root, data)?;
        }
        if enabled("binRefs") {
            warn_bin_refs(&root, data, &id, &mut warn);
        }
        // normalize.js runs asyncSteps before syncSteps. Bin names still
        // use the original package name, and filesystem diagnostics precede
        // any validation error from fixing name or version.
        if let Some(steps) = steps {
            // Explicit steps can select individual sync fixes outside
            // prepare's defaults. Bin handling stays in the filesystem pass.
            let selected: Vec<_> = steps
                .iter()
                .copied()
                .filter(|s| !matches!(*s, "bin" | "binDir" | "binRefs"))
                .collect();
            if !selected.is_empty() {
                pkg.normalize_steps_with_warnings(&selected, changes, warn)?;
            }
        } else {
            pkg.normalize_steps(SYNC, changes)?;
        }
        if pkg.original.is_none() {
            pkg.filename.clear();
        }
        Ok(pkg)
    }
}
