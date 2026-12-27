//! Native counterpart of pacote/bin/index.js for the standalone example.
//! Render values separately from binary stdout so a tarball is never decorated.
use crate::{
    fetcher::Fetcher,
    file::{FileFetcher, FileOptions},
    registry::RegistryFetcher,
};
use modpkg_config::Config;
use modpkg_npm_package_arg::npa;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, io::Write, path::Path};

pub const USAGE: &str = "Pacote - the package handler

Usage:
  pacote resolve <spec> [--long]
  pacote manifest <spec>
  pacote packument <spec>
  pacote tarball <spec> [<filename>|-]
  pacote extract <spec> <folder>

Accepts registry names and in-project tarballs. Use a new output path.
--long     Include integrity and source in resolution results.
--json     Print JSON, including for strings.
--help -h  Show this help.
--cache=<folder>  Select the archive cache.
";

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

/// Return a raw string, a preformatted JSON string, or a structured value
/// for the caller to inspect. None means binary output was already written.
pub fn run(
    conf: &Value,
    tty: bool,
    fetch: impl FnOnce(Command<'_>, &str) -> Result<Option<Value>, String>,
) -> Result<Option<Value>, String> {
    if conf["help"] == true || conf["h"] == true {
        return Ok(Some(USAGE.into()));
    }
    let request = command(conf)?;
    let spec = conf["_"][1].as_str().ok_or("missing package spec")?;
    let value = if request == Command::Resolve && conf["long"] == true {
        let manifest = fetch(Command::Manifest, spec)?.ok_or("missing manifest")?;
        let mut info = json!({});
        for key in ["resolved", "integrity", "from"] {
            if let Some(v) = manifest.get(format!("_{key}")) {
                info[key] = v.clone();
            }
        }
        info
    } else if let Some(value) = fetch(request, spec)? {
        value
    } else {
        return Ok(None);
    };
    if conf["json"]
        .as_bool()
        .unwrap_or(!tty && (value.is_object() || value.is_array()))
    {
        Ok(Some(
            serde_json::to_string_pretty(&value)
                .map_err(|e| e.to_string())?
                .into(),
        ))
    } else {
        Ok(Some(value))
    }
}

fn save(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = target.parent().ok_or("missing output directory")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    temp.write_all(bytes).map_err(|e| e.to_string())?;
    temp.persist_noclobber(target).map_err(|e| e.to_string())?;
    Ok(())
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
                    | "json"
                    | "allowFile"
                    | "allowRegistry"
                    | "defaultTag"
                    | "fullReadJson"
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
        ("offline", "offline"),
        ("preferOffline", "prefer-offline"),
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
    let config = Config::load_from(root, env, &cli, None).map_err(|e| e.to_string())?;
    let input = npa(spec, root).map_err(|e| e.to_string())?;
    let integrity = conf
        .get("integrity")
        .map(|s| s.as_str().ok_or("invalid integrity option"))
        .transpose()?;
    let tag = config.get("tag").unwrap_or("latest");
    let extract = |dir: &str, callback: &mut dyn FnMut(&Path) -> Result<Value, String>| {
        let path = root.join(dir);
        fs::create_dir(&path).map_err(|e| e.to_string())?;
        callback(&path)
    };
    let output = |target: Option<&str>, bytes: &[u8], stdout: &mut dyn Write| {
        if let Some(name) = target {
            save(&root.join(name), bytes)
        } else {
            stdout.write_all(bytes).map_err(|e| e.to_string())
        }
    };
    let value = match Fetcher::get_with_policy(&input, &config, Some(true))? {
        Fetcher::File(package) => {
            let source = FileFetcher::open_with_options(
                root,
                &package.raw_spec,
                &root.join(cache),
                &FileOptions {
                    integrity,
                    full_read_json: conf["fullReadJson"] == true,
                    ..Default::default()
                },
            )?;
            match command {
                Command::Resolve => source.manifest()["_resolved"].clone(),
                Command::Manifest => source.manifest().clone(),
                Command::Packument => source.packument(tag)?,
                Command::Tarball(dest) => {
                    output(dest, source.tarball(), stdout)?;
                    return Ok(None);
                }
                Command::Extract(dir) => extract(dir, &mut |path| {
                    source.extract(path).map_err(|e| e.to_string())
                })?,
            }
        }
        Fetcher::Registry(package) => {
            let name = package
                .name
                .as_deref()
                .ok_or("missing registry package name")?;
            let mut source = RegistryFetcher::new(&config, name, &package.raw_spec, integrity)?
                .with_full_metadata();
            match command {
                Command::Resolve => source.resolve()?.into(),
                Command::Manifest => {
                    let mut result = source.manifest()?.clone();
                    result["_from"] = spec.into();
                    result
                }
                Command::Packument => source.packument()?.clone(),
                Command::Tarball(dest) => {
                    output(dest, &source.tarball()?, stdout)?;
                    return Ok(None);
                }
                Command::Extract(dir) => extract(dir, &mut |path| source.extract(path))?,
            }
        }
        _ => return Err("ENOTSUP: expected a registry package or local tarball".into()),
    };
    Ok(Some(value))
}
