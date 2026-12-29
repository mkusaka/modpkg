//! Optional installed manuals, following npm/cli lib/commands/help.js.
//! Never consult a project's man directory, shell or viewer configuration.
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug)]
struct Page {
    path: PathBuf,
    section: u8,
    name: String,
}
impl Page {
    fn topic(&self) -> &str {
        self.name.strip_prefix("npm-").unwrap_or(&self.name)
    }
    fn html(&self, root: &Path) -> Result<String, String> {
        let section = match self.section {
            1 => "commands",
            5 => "configuring-npm",
            7 => "using-npm",
            _ => return Err("No HTML documentation for this section".into()),
        };
        let html = root
            .join("docs/output")
            .join(section)
            .join(format!("{}.html", self.name));
        url::Url::from_file_path(html)
            .map(String::from)
            .map_err(|_| "Invalid documentation path".into())
    }
    fn command(&self, viewer: &str) -> Result<Command, String> {
        if viewer == "woman" {
            let mut cmd = Command::new("emacsclient");
            // Serialize the path as a string literal, never as Lisp syntax.
            // A lossy conversion could point the viewer at a different file.
            let path = self.path.to_str().ok_or("Invalid UTF-8 manual path")?;
            let path = serde_json::to_string(path).map_err(|e| e.to_string())?;
            cmd.arg("-e").arg(format!("(woman-find-file {path})"));
            Ok(cmd)
        } else {
            let mut cmd = Command::new("man");
            cmd.arg(&self.path);
            Ok(cmd)
        }
    }
}

fn root() -> Option<PathBuf> {
    let bin = std::env::current_exe().ok()?;
    let dir = bin.parent()?;
    let root = dir.parent()?.join("share/mod");
    root.join("man").is_dir().then_some(root)
}

fn pages(root: &Path) -> Vec<Page> {
    let mut result = vec![];
    for section in 0..=9 {
        let dir = root.join(format!("man/man{section}"));
        if dir.is_symlink() {
            continue;
        }
        let Ok(files) = fs::read_dir(dir) else {
            continue;
        };
        for file in files.flatten() {
            if !file.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let Ok(filename) = file.file_name().into_string() else {
                continue;
            };
            // npm/cli 7acc3775 lib/commands/help.js accepts a suffix after
            // the section. Limit installed manuals to known compression formats.
            let stem = match filename.rsplit_once('.') {
                Some((stem, "gz" | "bz2" | "xz" | "zst" | "lzma" | "Z")) => stem,
                _ => filename.as_str(),
            };
            let Some((title, number)) = stem.rsplit_once('.') else {
                continue;
            };
            if number != section.to_string()
                || title.is_empty()
                || !title
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                continue;
            }
            result.push(Page {
                path: file.path(),
                section,
                name: title.to_owned(),
            });
        }
    }
    result.sort_by(|a, b| {
        let order = (a.section, &a.name).cmp(&(b.section, &b.name));
        order.then_with(|| a.path.cmp(&b.path))
    });
    result
}

fn topics(pages: &[Page]) -> Vec<String> {
    let mut topics = vec!["help".to_owned()];
    for page in pages {
        // Completion uses *.[0-9] even though lookup accepts compressed pages.
        let ext = page.path.extension().and_then(|ext| ext.to_str());
        if !ext.is_some_and(|s| matches!(s.as_bytes(), [b'0'..=b'9'])) {
            continue;
        }
        if !topics.iter().any(|s| s == page.topic()) {
            topics.push(page.topic().to_owned());
        }
    }
    // npm/cli 7acc3775 help.js returns Object.keys of a deduplicated
    // object. Integer keys come first, with other topics in insertion order.
    topics.sort_by_key(|name| modpkg_cli::display::array_index(name).unwrap_or(u32::MAX));
    topics
}

// Concise fallbacks for npm/cli docs/lib/content/configuring-npm/*.md.
// The npm package can run without an installed share/mod/man directory.
const CONFIG_TOPICS: &[(&str, &str)] = &[
    (
        "npmrc",
        "npmrc(5) — npm configuration files\n\n\
         Write one key = value setting per line. A project .npmrc overrides\n\
         ~/.npmrc, which overrides the global npmrc. Environment variables\n\
         and command-line options can override file settings.\n\n\
         Use mod config get registry to inspect the active registry.\n\
         See mod help 7 config for the list of settings.",
    ),
    (
        "package-json",
        "package.json(5) — Package manifest\n\n\
         The dependencies and devDependencies fields in this JSON object\n\
         map package names to version ranges or sources. The scripts field\n\
         maps task names to commands. The workspaces field lists local packages.\n\n\
         Use mod pkg get name version to read fields and mod run to list scripts.\n\
         See mod help pkg for editing commands.",
    ),
    (
        "package-lock-json",
        "package-lock.json(5) — Dependency lockfile\n\n\
         The root lockfile records the resolved package tree. Commit it with\n\
         package.json. Use mod install to update the tree and mod ci to install\n\
         from a compatible lockfile without rewriting it.\n\n\
         The hidden node_modules/.package-lock.json describes the local install.\n\
         See mod help ci for installation options.",
    ),
];

pub(super) fn config_topic(term: &str, section: Option<u8>) -> Option<&'static str> {
    if section.is_some_and(|n| n != 5) {
        return None;
    }
    let pattern = matcher(&term.replacen(".json", "-json", 1))?;
    CONFIG_TOPICS
        .iter()
        .find_map(|&(name, text)| pattern.is_match(name).then_some(text))
}

pub(crate) fn completion() -> Vec<String> {
    let mut names = if let Some(path) = root() {
        topics(&pages(&path))
    } else {
        let mut commands = super::COMMANDS
            .iter()
            .map(|r| r.0.to_owned())
            .filter(|name| name != "help")
            .collect::<Vec<_>>();
        commands.sort();
        commands.insert(0, "help".into());
        commands
    };
    for &(name, _) in CONFIG_TOPICS {
        if !names.iter().any(|topic| topic == name) {
            names.push(name.into());
        }
    }
    names
}

pub(super) fn matcher(term: &str) -> Option<globset::GlobMatcher> {
    // Support the optional prefix form used by npm help, e.g. ?(un)publish.
    let pattern =
        if let Some((prefix, rest)) = term.strip_prefix("?(").and_then(|s| s.split_once(')')) {
            if prefix.contains('|')
                && prefix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'|'))
            {
                format!("{{,{}}}{rest}", prefix.replace('|', ","))
            } else {
                format!("{{,{prefix}}}{rest}")
            }
        } else {
            term.to_owned()
        };
    globset::GlobBuilder::new(&pattern)
        .empty_alternates(true)
        .build()
        .ok()
        .map(|glob| glob.compile_matcher())
}

fn find<'a>(list: &'a [Page], section: Option<u8>, topic: &str) -> Option<&'a Page> {
    let arg = topic.replacen(".json", "-json", 1);
    let pat = matcher(&arg)?;
    list.iter().find(|page| {
        section.is_none_or(|n| n == page.section)
            && (pat.is_match(page.topic()) || pat.is_match(&page.name))
    })
}

fn error(code: Option<impl std::fmt::Display>, message: String) -> String {
    code.map_or(message, |n| format!("help process exited with code: {n}"))
}

// promise-spawn exposes the symbolic system error for a failed spawn,
// and the numeric exit status only when the viewer actually started.
fn spawn_error(err: std::io::Error) -> String {
    use std::io::ErrorKind;
    let code = match err.kind() {
        ErrorKind::NotFound => "ENOENT",
        ErrorKind::PermissionDenied => "EACCES",
        ErrorKind::NotADirectory => "ENOTDIR",
        _ => return error(err.raw_os_error(), err.to_string()),
    };
    error(Some(code), String::new())
}

#[cfg(unix)]
fn signal_name(signal: i32) -> Option<&'static str> {
    Some(match signal {
        libc::SIGHUP => "SIGHUP",
        libc::SIGINT => "SIGINT",
        libc::SIGQUIT => "SIGQUIT",
        libc::SIGILL => "SIGILL",
        libc::SIGTRAP => "SIGTRAP",
        libc::SIGABRT => "SIGABRT",
        libc::SIGBUS => "SIGBUS",
        libc::SIGFPE => "SIGFPE",
        libc::SIGKILL => "SIGKILL",
        libc::SIGUSR1 => "SIGUSR1",
        libc::SIGSEGV => "SIGSEGV",
        libc::SIGUSR2 => "SIGUSR2",
        libc::SIGPIPE => "SIGPIPE",
        libc::SIGALRM => "SIGALRM",
        libc::SIGTERM => "SIGTERM",
        _ => return None,
    })
}

pub(super) fn show(topic: &str, section: Option<u8>, viewer: &str) -> Result<bool, String> {
    let Some(root) = root() else { return Ok(false) };
    let list = pages(&root);
    let Some(page) = find(&list, section, topic) else {
        return Ok(false);
    };
    if viewer == "browser" {
        let url = page.html(&root)?;
        let cfg = modpkg_config::Config::load(Path::new(".")).map_err(|e| e.to_string())?;
        if let Some(url) = crate::utils::open_url::open(&cfg, &url, true)? {
            println!("help available at the following URL\n{url}")
        }
    } else {
        let status = page.command(viewer)?.status().map_err(spawn_error)?;
        #[cfg(unix)]
        if let Some(signal) = status.signal().and_then(signal_name) {
            // Report the selected manual, never a viewer expression or
            // user-supplied shell text. Keep each log field on one line.
            let command = if viewer == "woman" {
                "emacsclient".to_owned()
            } else {
                let path = page.path.to_string_lossy();
                if path.contains(char::is_control) {
                    "man".to_owned()
                } else {
                    format!("man {path}")
                }
            };
            return Err(format!(
                "command failed\nsignal {signal}\ncommand {command}"
            ));
        }
        if !status.success() {
            return Err(error(status.code(), "command failed".into()));
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(entries: &[(u8, &str)]) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        for (section, title) in entries {
            let dir = tmp.path().join(format!("man/man{section}"));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(title), format!(".TH {title} {section}")).unwrap();
        }
        tmp
    }
    fn manuals() -> tempfile::TempDir {
        fixture(&[
            (5, "npmrc.5"),
            (5, "install.5"),
            (5, "package-json.5"),
            (1, "npm-whoami.1"),
            (1, "npm-install.1"),
            (1, "npm-uninstall.1"),
            (1, "npm-unpublish.1"),
            (7, "disputes.7"),
            (7, "config.7"),
        ])
    }
    #[test]
    fn complete_pages() {
        let d = manuals();
        assert_eq!(
            topics(&pages(d.path())),
            [
                "help",
                "install",
                "uninstall",
                "unpublish",
                "whoami",
                "npmrc",
                "package-json",
                "config",
                "disputes"
            ]
        );
    }
    #[test]
    fn completion_orders_integer_topics_before_named_pages() {
        let dir = fixture(&[
            (1, "npm-10.1"),
            (1, "npm-01.1"),
            (5, "2.5"),
            (7, "10.7"),
            (7, "4294967295.7"),
            (7, "4294967294.7"),
        ]);
        assert_eq!(
            topics(&pages(dir.path())),
            ["2", "10", "4294967294", "help", "01", "4294967295"]
        );
    }

    #[test]
    fn only_the_first_json_suffix_is_replaced() {
        let dir = fixture(&[(5, "data-json-json.5")]);
        let list = pages(dir.path());
        assert!(find(&list, Some(5), "data-json.json").is_some());
        assert!(find(&list, Some(5), "data.json.json").is_none());
    }

    #[test]
    fn man_command() {
        let d = manuals();
        let list = pages(d.path());
        for (topic, name) in [
            ("whoami", "npm-whoami.1"),
            ("package.json", "package-json.5"),
            ("un*", "npm-uninstall.1"),
        ] {
            let cmd = find(&list, None, topic).unwrap().command("man").unwrap();
            assert_eq!(cmd.get_program(), "man");
            assert_eq!(cmd.get_args().len(), 1);
            assert!(Path::new(cmd.get_args().next().unwrap()).ends_with(name));
        }
    }
    #[test]
    fn browser_urls() {
        let d = manuals();
        let list = pages(d.path());
        for (section, topic, suffix) in [
            (1, "install", "commands/npm-install.html"),
            (5, "install", "configuring-npm/install.html"),
            (7, "config", "using-npm/config.html"),
        ] {
            let url = find(&list, Some(section), topic)
                .unwrap()
                .html(d.path())
                .unwrap();
            assert!(
                url.starts_with("file:///") && url.ends_with(suffix),
                "{url}"
            );
        }
    }
    #[test]
    fn optional_prefix() {
        let d = manuals();
        let list = pages(d.path());
        let page = find(&list, None, "?(un)publish").unwrap();
        // Extend npm/cli 7acc3775 help.js with optional glob alternatives.
        let alternate = find(&list, None, "?(re|un)publish").unwrap();
        assert_eq!(alternate.path, page.path);
        let bare = find(&list, None, "?(re|un)install").unwrap();
        assert!(bare.path.ends_with("npm-install.1"));
        let cmd = page.command("woman").unwrap();
        assert_eq!(cmd.get_program(), "emacsclient");
        assert_eq!(cmd.get_args().len(), 2);
        assert_eq!(cmd.get_args().next().unwrap(), "-e");
        let expr = cmd.get_args().nth(1).unwrap().to_string_lossy();
        // The native viewer uses a Lisp string, including escaped Windows
        // separators, rather than interpolating an unquoted file name.
        let literal = expr
            .strip_prefix("(woman-find-file ")
            .and_then(|s| s.strip_suffix(')'))
            .unwrap();
        let selected: String = serde_json::from_str(literal).unwrap();
        let expected = d.path().join("man/man1/npm-unpublish.1");
        assert_eq!(Path::new(&selected), expected);
        assert!(expr.starts_with("(woman-find-file \"") && expr.ends_with("npm-unpublish.1\")"));
    }
    #[test]
    fn woman_path_is_one_quoted_argument() {
        // Inspect the prepared argument vector without launching a viewer.
        let page = Page {
            path: PathBuf::from("C:\\Docs\\O'Reilly \"notes\"\n(café)\\npm-unpublish.1"),
            section: 1,
            name: "npm-unpublish".into(),
        };
        let command = page.command("woman").unwrap();
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args.len(), 2);
        assert_eq!(args[0], "-e");
        assert_eq!(
            args[1],
            r#"(woman-find-file "C:\\Docs\\O'Reilly \"notes\"\n(café)\\npm-unpublish.1")"#
        );
    }

    #[cfg(unix)]
    #[test]
    fn woman_does_not_replace_invalid_path_bytes() {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::OsStr::from_bytes(b"/tmp/\xff/npm-unpublish.1");
        let page = Page {
            path: path.into(),
            section: 1,
            name: "npm-unpublish".into(),
        };
        let err = page.command("woman").unwrap_err();
        assert_eq!(err, "Invalid UTF-8 manual path");
        let man = page.command("man").unwrap();
        assert_eq!(man.get_args().next(), Some(path));
    }

    #[test]
    fn lower_section() {
        let d = fixture(&[
            (6, "npm-install.6"),
            (1, "npm-install.1"),
            (5, "install.5"),
            (7, "npm-install.7"),
        ]);
        assert!(
            find(&pages(d.path()), None, "install")
                .unwrap()
                .path
                .ends_with("npm-install.1")
        );
    }
    // Extend npm/cli 7acc3775 test/lib/commands/help.js section and
    // completion fixtures to cover compressed files and duplicate formats.
    #[test]
    fn compressed_manual_lookup_and_completion() {
        let d = fixture(&[
            (1, "npm-install.1.xz"),
            (5, "install.5"),
            (5, "package-json.5.bz2"),
            (7, "config.7.gz"),
            (7, "config.7"),
            (7, "disputes.7.zst"),
        ]);
        let list = pages(d.path());
        let page = find(&list, None, "install").unwrap();
        assert!(page.path.ends_with("npm-install.1.xz"));
        let html = page.html(d.path()).unwrap();
        assert!(html.ends_with("commands/npm-install.html"));
        for (topic, file) in [
            ("package.json", "package-json.5.bz2"),
            ("config", "config.7"),
            ("disputes", "disputes.7.zst"),
        ] {
            assert!(find(&list, None, topic).unwrap().path.ends_with(file));
        }
        assert_eq!(topics(&list), ["help", "install", "config"]);
    }
    #[test]
    fn strange_extensions() {
        let d = fixture(&[(1, "config.1strange"), (5, "config.5"), (6, "config.6ssl")]);
        assert!(
            find(&pages(d.path()), None, "config")
                .unwrap()
                .path
                .ends_with("config.5")
        );
    }
    #[test]
    fn symbolic_spawn_error() {
        assert_eq!(
            error(Some("SPAWN_ERR"), "errrrr".into()),
            "help process exited with code: SPAWN_ERR"
        );
    }
    #[test]
    fn process_errors() {
        assert_eq!(
            error(Some(7), "ignored".into()),
            "help process exited with code: 7"
        );
        assert_eq!(error(None::<i32>, "errrrr".into()), "errrrr");
    }
}
