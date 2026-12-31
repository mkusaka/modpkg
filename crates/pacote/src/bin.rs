//! Native counterpart of pacote/bin/index.js for the standalone example.
//! Render values separately from binary stdout so a tarball is never decorated.
use crate::{
    fetcher::{FetchSource, Fetcher},
    file::{FileEvent, FileFetcher, FileOptions},
    registry::RegistryFetcher,
    truthy,
};
use modpkg_config::Config;
use modpkg_npm_package_arg::npa;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, io::Write, path::Path};

// npm/pacote v22.0.1 bin/index.js (ISC), with the native package version.
pub const USAGE: &str = concat!(
    "Pacote - The JavaScript Package Handler, v",
    env!("CARGO_PKG_VERSION"),
    "

Usage:

  pacote resolve <spec>
    Resolve a specifier and output the fully resolved target
    Returns integrity and from if '--long' flag is set.

  pacote manifest <spec>
    Fetch a manifest and print to stdout

  pacote packument <spec>
    Fetch a full packument and print to stdout

  pacote tarball <spec> [<filename>]
    Fetch a package tarball and save to <filename>
    If <filename> is missing or '-', the tarball will be streamed to stdout.

  pacote extract <spec> <folder>
    Extract a package to the destination folder.

Configuration values all match the names of configs passed to npm, or
options passed to Pacote.  Additional flags for this executable:

  --long     Print an object from 'resolve', including integrity and spec.
  --json     Print result objects as JSON rather than node's default.
             (This is the default if stdout is not a TTY.)
  --help -h  Print this helpful text.

For example '--cache=/path/to/folder' will use that folder as the cache.
"
);

pub fn parse_arg(arg: &str, home: &str) -> (String, Value) {
    let raw = arg.strip_prefix("--").unwrap_or(arg);
    let (key, v) = raw.split_once('=').unwrap_or((raw, ""));
    let no = v.is_empty() && key.starts_with("no-");
    let key = if no { &key[3..] } else { key };
    let mut out = String::new();
    let mut chars = key.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '-' && chars.peek().is_some_and(char::is_ascii_lowercase) {
            out.push(chars.next().unwrap().to_ascii_uppercase())
        } else {
            out.push(c)
        }
    }
    if out == "tag" {
        out = "defaultTag".to_owned()
    }
    let value = if v.is_empty() {
        Value::Bool(!no)
    } else if let Some(path) = v.strip_prefix('~') {
        format!("{home}{path}").into()
    } else {
        v.into()
    };
    (out, value)
}

pub fn parse(args: &[String], home: &str) -> Value {
    let mut conf = json!({"_":[],"cache":format!("{home}/.npm/_cacache")});
    let mut positional = false;
    for arg in args {
        if !positional && arg == "--" {
            positional = true;
        } else if !positional && arg == "-h" {
            conf["help"] = true.into();
        } else if !positional && arg.starts_with("--") {
            let (key, value) = parse_arg(arg, home);
            if key != "_" {
                conf[key] = value;
            }
        } else {
            conf["_"].as_array_mut().unwrap().push(arg.as_str().into());
        }
    }
    conf
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command<'a> {
    Resolve,
    Manifest,
    Packument,
    Tarball(Option<&'a str>),
    Extract(&'a str),
}

pub fn command(conf: &Value) -> Result<Command<'_>, String> {
    let dest = conf["_"][2].as_str().filter(|s| !s.is_empty());
    match conf["_"][0].as_str().unwrap_or("undefined") {
        "resolve" => Ok(Command::Resolve),
        "manifest" => Ok(Command::Manifest),
        "packument" => Ok(Command::Packument),
        "tarball" => Ok(Command::Tarball(dest.filter(|s| *s != "-"))),
        "extract" => dest
            .map(Command::Extract)
            .ok_or("missing extraction directory".into()),
        other => Err(format!("bad command: {other}")),
    }
}

/// Side effects of pacote's main entry point. A streamed tarball requires
/// no further writes, and a synchronous usage error does not request exit.
#[derive(Debug, Default)]
pub struct MainOutput {
    pub stdout: Option<Value>,
    pub stderr: Vec<String>,
    pub exit_code: Option<u8>,
}

fn wants_help(conf: &Value) -> bool {
    truthy(&conf["help"]) || truthy(&conf["h"])
}

pub fn main(
    args: &[String],
    home: &str,
    tty: bool,
    fetch: impl FnOnce(&Value, Command<'_>, &str) -> Result<Option<Value>, String>,
) -> MainOutput {
    let conf = parse(args, home);
    let mut output = MainOutput::default();
    if !wants_help(&conf)
        && let Err(error) = command(&conf)
        && error.starts_with("bad command: ")
    {
        output.stderr = vec![error, USAGE.to_owned()];
        return output;
    }
    match run(&conf, tty, |cmd, spec| fetch(&conf, cmd, spec)) {
        Ok(value) => output.stdout = value,
        Err(error) => {
            output.stderr.push(error);
            output.exit_code = Some(1);
        }
    }
    output
}

/// Return a raw string, a preformatted JSON string, or a structured value
/// for the caller to inspect. None means no further output is needed.
pub fn run(
    conf: &Value,
    tty: bool,
    fetch: impl FnOnce(Command<'_>, &str) -> Result<Option<Value>, String>,
) -> Result<Option<Value>, String> {
    if wants_help(conf) {
        return Ok(Some(USAGE.into()));
    }
    let request = command(conf)?;
    let spec = conf["_"][1].as_str().ok_or("missing package spec")?;
    let value = if request == Command::Resolve && truthy(&conf["long"]) {
        let mut manifest = fetch(Command::Manifest, spec)?.ok_or("missing manifest")?;
        // Move only the three public fields in declaration order. A
        // missing value is omitted by JSON.stringify, unlike null.
        let mut info = serde_json::Map::with_capacity(3);
        for (source, key) in [
            ("_resolved", "resolved"),
            ("_integrity", "integrity"),
            ("_from", "from"),
        ] {
            if let Some(value) = manifest.get_mut(source) {
                info.insert(key.into(), value.take());
            }
        }
        Value::Object(info)
    } else if let Some(value) = fetch(request, spec)? {
        value
    } else {
        return Ok(None);
    };
    // main only logs a truthy result, even with an explicit --json.
    if !truthy(&value) {
        return Ok(None);
    }
    let pretty = match conf.get("json") {
        Some(flag) => truthy(flag),
        None => !tty && (value.is_object() || value.is_array()),
    };
    if pretty {
        Ok(Some(
            modpkg_package_json::render_js_value(&value, "  ")
                .map_err(|e| e.to_string())?
                .into(),
        ))
    } else {
        Ok(Some(value))
    }
}

fn save(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = target.parent().ok_or("missing output directory")?;
    crate::file::save_tarball(dir, target, bytes).map_err(|e| e.to_string())
}

fn verbose_file_event(source: &str, event: FileEvent) {
    // A file name may contain newlines or terminal control characters.
    let mut label = String::with_capacity(source.len());
    for c in source.chars() {
        if c.is_control() {
            label.extend(c.escape_default());
        } else if c == '/' {
            label.push(std::path::MAIN_SEPARATOR);
        } else {
            label.push(c);
        }
    }
    let source = label;
    let message = match event {
        FileEvent::CacheHit => format!("http cache {source} (cache hit)"),
        FileEvent::CorruptCache => {
            format!("warn tarball cached data for {source} failed verification. Refreshing cache.")
        }
        FileEvent::ReadSource => format!("verbose tarball reading {source}"),
        FileEvent::InvalidPin => format!("warn tarball invalid integrity for {source}"),
        FileEvent::ChecksumMismatch => format!("warn tarball checksum failed for {source}"),
    };
    let _ = writeln!(std::io::stderr().lock(), "{message}");
}

pub fn fetch(
    root: &Path,
    conf: &Value,
    env: &BTreeMap<String, String>,
    command: Command<'_>,
    spec: &str,
    stdout: &mut dyn Write,
) -> Result<Option<Value>, String> {
    let cache = Path::new(conf["cache"].as_str().ok_or("invalid cache path")?);
    if let Some(key) = conf.as_object().and_then(|map| {
        map.keys().find(|key| {
            !matches!(
                key.as_str(),
                "_" | "cache"
                    | "long"
                    | "loglevel"
                    | "json"
                    | "allowFile"
                    | "allowRegistry"
                    | "defaultTag"
                    | "fullReadJson"
                    | "allowGitIgnore"
                    | "integrity"
                    | "registry"
                    | "offline"
                    | "preferOffline"
                    | "help"
                    | "h"
            )
        })
    }) {
        return Err(format!("ENOTSUP: unsupported option {key}"));
    }
    let verbose = conf.get("loglevel").is_some();
    if verbose && conf["loglevel"] != "verbose" {
        return Err("ENOTSUP: expected --loglevel=verbose".to_owned());
    }
    let mut cli = BTreeMap::new();
    let base = if cache.ends_with("_cacache") {
        cache.parent().unwrap_or(cache)
    } else {
        cache
    };
    cli.insert("cache".to_owned(), root.join(base).display().to_string());
    for (key, name) in [
        ("allowFile", "allow-file"),
        ("allowRegistry", "allow-registry"),
        ("registry", "registry"),
        ("defaultTag", "tag"),
    ] {
        if let Some(value) = conf.get(key) {
            cli.insert(
                name.to_owned(),
                value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string()),
            );
        }
    }
    // pacote/bin/index.js leaves explicit values as strings. The
    // fetcher applies !! before npm's configuration layer can parse
    // "false" or "0" as boolean false. --no-offline is already false.
    for (key, name) in [("offline", "offline"), ("preferOffline", "prefer-offline")] {
        if let Some(value) = conf.get(key) {
            cli.insert(name.to_owned(), truthy(value).to_string());
        }
    }
    let config = Config::load_from(root, env, &cli, None).map_err(|e| e.to_string())?;
    let input = npa(spec, root).map_err(|e| e.to_string())?;
    let integrity = conf
        .get("integrity")
        .map(|s| s.as_str().ok_or("invalid integrity option"))
        .transpose()?;
    let tag = config.get("tag").unwrap_or("latest");
    let allow_git_ignore = truthy(&conf["allowGitIgnore"]);
    match Fetcher::get_with_policy(&input, &config, Some(true))? {
        Fetcher::File(package) => {
            FileFetcher::check_type(package)?;
            let mut source = FileFetcher::open_observed(
                root,
                &package.raw_spec,
                &root.join(cache),
                &FileOptions {
                    integrity,
                    full_read_json: truthy(&conf["fullReadJson"]),
                    ..Default::default()
                },
                |source, event| {
                    if verbose {
                        verbose_file_event(source, event);
                    }
                },
            )?
            .with_git_ignore(allow_git_ignore);
            if let Command::Tarball(Some(name)) = command {
                // The file fetcher already knows which digests were read
                // from cache and which were computed during a source read.
                return source
                    .tarball_file_with_info(&root.join(name))
                    .map(Some)
                    .map_err(|e| e.to_string());
            }
            execute(&mut source, root, command, tag, stdout)
        }
        Fetcher::Registry(package) => {
            RegistryFetcher::check_type(package)?;
            let name = package
                .name
                .as_deref()
                .ok_or("missing registry package name")?;
            let mut source = RegistryFetcher::new(&config, name, &package.raw_spec, integrity)?
                .with_full_metadata()
                .with_git_ignore(allow_git_ignore);
            if command == Command::Manifest {
                let mut record = source.inspect_manifest()?;
                // The installer keeps resolved and integrity for lockfile
                // construction. Pacote reports its additions under _ names.
                if let Some(fields) = record.as_object_mut() {
                    fields.shift_remove("resolved");
                    fields.shift_remove("integrity");
                }
                return Ok(Some(record));
            }
            execute(&mut source, root, command, tag, stdout)
        }
        _ => Err("ENOTSUP: expected a registry package or local tarball".into()),
    }
}

fn execute(
    source: &mut impl FetchSource,
    root: &Path,
    command: Command<'_>,
    tag: &str,
    stdout: &mut dyn Write,
) -> Result<Option<Value>, String> {
    let value = match command {
        Command::Resolve => source.resolve()?.into(),
        Command::Manifest => source.manifest()?,
        Command::Packument => source.packument(tag)?,
        Command::Tarball(None) => {
            let bytes = source.tarball()?;
            stdout.write_all(&bytes).map_err(|e| e.to_string())?;
            return Ok(None);
        }
        Command::Tarball(Some(name)) => {
            // Only streaming to stdout suppresses the result. A named
            // destination returns metadata after successful publication.
            let manifest = source.manifest()?;
            let bytes = source.tarball()?;
            let integrity = crate::registry::download_integrity(&bytes, &manifest["_integrity"])?;
            save(&root.join(name), &bytes)?;
            json!({
                "integrity":integrity,
                "resolved":manifest["_resolved"],
                "from":manifest["_from"]
            })
        }
        Command::Extract(dir) => {
            let path = root.join(dir);
            // pacote/lib/fetcher.js creates missing ancestors recursively.
            // Keep exclusive creation of the leaf so extraction never
            // empties or merges with an existing destination.
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            fs::create_dir(&path).map_err(|e| e.to_string())?;
            source.extract(&path)?
        }
    };
    Ok(Some(value))
}
