//! PackageUrlCommand plus npm/cli repo, docs and bugs.
use modpkg_config::Config;
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use modpkg_pacote::registry::{packument, pick_options};
use serde_json::Value;
use std::path::Path;
use url::Url;

pub(super) fn metadata(cfg: &Config, arg: &str) -> Result<Value, String> {
    let base = cfg
        .path(modpkg_config::Source::Project)
        .and_then(Path::parent)
        .unwrap_or(Path::new("."));
    metadata_at(cfg, arg, base)
}

fn allow_directory(cfg: &Config) -> Result<(), String> {
    if cfg.get("allow-directory") == Some("none") {
        return Err(
            "EALLOWDIRECTORY: Fetching packages of type \"directory\" have been disabled".into(),
        );
    }
    Ok(())
}

fn metadata_at(cfg: &Config, arg: &str, base: &Path) -> Result<Value, String> {
    let spec = npa(arg, base).map_err(|e| e.to_string())?;
    if spec.kind == Kind::Directory {
        allow_directory(cfg)?;
        let path = spec.fetch_spec.as_deref().ok_or("invalid package path")?;
        let dir = Path::new(path);
        return PackageJson::load(dir)
            .map(|pkg| pkg.content)
            .map_err(|error| {
                if error.starts_with("ENOENT:") {
                    crate::utils::error_message::missing_manifest(&dir.join("package.json"))
                } else {
                    error
                }
            });
    }
    // PackageUrlCommand requests a root manifest. Use the same in-project
    // archive validation as install, without reifying or running any hooks.
    if spec.kind == Kind::File {
        if cfg.get("allow-file") == Some("none") {
            return Err("EALLOWFILE".into());
        }
        return modpkg_pacote::file::manifest(base, &spec.raw_spec);
    }
    let spec = spec.sub_spec.as_deref().unwrap_or(&spec);
    if !matches!(spec.kind, Kind::Version | Kind::Tag | Kind::Range) {
        return Err("ENOTSUP: expected directory, local tarball or registry package".into());
    }
    let name = spec.name.as_deref().ok_or("missing package name")?;
    let escaped = spec.escaped_name.as_deref().ok_or("invalid package name")?;
    let url = format!(
        "{}/{}",
        cfg.registry_for(name).trim_end_matches('/'),
        escaped
    );
    let pack = packument(&url, cfg)?;
    let opts = pick_options(cfg, name)?;
    let wanted = spec.fetch_spec.as_deref().unwrap_or("*");
    let result = modpkg_npm_pick_manifest::pick_manifest(&pack, wanted, &opts)
        .map_err(|e| format!("{}: {}", e.code, e.message))?;
    if result["name"] != name {
        return Err("EMANIFESTMISMATCH: unexpected package name".into());
    }
    Ok(result)
}

fn hosted_link(
    h: &modpkg_hosted_git_info::GitHost,
    command: &str,
    directory: Option<&str>,
) -> Option<String> {
    let gist = h.provider == "gist";
    let mut base = if gist {
        format!("https://{}/{}", h.domain, h.project)
    } else {
        format!("https://{}/{}/{}", h.domain, h.user.as_ref()?, h.project)
    };
    if command == "bugs" {
        return match h.provider {
            "sourcehut" => None,
            "gist" => Some(base),
            _ => Some(format!("{base}/issues")),
        };
    }
    let directory = directory.filter(|d| !d.is_empty() && command == "repo");
    let reference = h.committish.as_deref().filter(|s| !s.is_empty());
    if reference.is_some() || directory.is_some() {
        let branch = reference.unwrap_or("HEAD").replace('/', "%2F");
        if gist {
            if reference.is_some() {
                base.push_str(&format!("/{branch}"));
            }
        } else {
            let tree = if h.provider == "bitbucket" {
                "src"
            } else {
                "tree"
            };
            base.push_str(&format!("/{tree}/{branch}"));
        }
    }
    if let Some(d) = directory {
        base.push(if gist { '#' } else { '/' });
        base.push_str(d.trim_start_matches('/'));
    }
    if command == "docs" && !gist {
        base.push_str("#readme");
    }
    Some(base)
}

fn package_url(command: &str, mani: &Value) -> Result<String, String> {
    let repository = &mani["repository"];
    let source = repository
        .as_str()
        .or_else(|| repository["url"].as_str())
        .filter(|s| !s.is_empty());
    let hosted =
        source.and_then(|s| modpkg_hosted_git_info::from_url(s.strip_prefix("git+").unwrap_or(s)));
    let fallback = || {
        format!(
            "https://www.npmjs.com/package/{}",
            mani["name"].as_str().unwrap_or("undefined")
        )
    };
    let hosted = || {
        hosted
            .as_ref()
            .and_then(|h| hosted_link(h, command, repository["directory"].as_str()))
    };
    let value = match command {
        "docs" => mani["homepage"]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .or_else(hosted)
            .unwrap_or_else(fallback),
        "bugs" => {
            let bugs = &mani["bugs"];
            bugs.as_str()
                .or_else(|| bugs["url"].as_str())
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    bugs["email"]
                        .as_str()
                        .filter(|email| !email.is_empty())
                        .map(|email| format!("mailto:{email}"))
                })
                .or_else(hosted)
                .unwrap_or_else(fallback)
        }
        _ => {
            if let Some(link) = hosted() {
                link
            } else {
                let raw = source.ok_or("no repository")?;
                let url = Url::parse(raw).map_err(|_| "no repository: could not get url")?;
                let host = url.host_str().ok_or("no repository: could not get url")?;
                let scheme = if url.scheme() == "git+http" {
                    "http"
                } else {
                    "https"
                };
                format!("{scheme}://{host}{}", url.path().trim_end_matches(".git"))
            }
        }
    };
    let parsed = Url::parse(&value).map_err(|_| "Invalid URL")?;
    if value.chars().any(char::is_control)
        || !(matches!(parsed.scheme(), "https" | "http")
            && parsed.has_host()
            && parsed.username().is_empty()
            && parsed.password().is_none()
            || command == "bugs" && parsed.scheme() == "mailto")
    {
        return Err("Invalid URL".into());
    }
    Ok(value)
}

pub fn repo(command: &str, args: &[String], json: bool) -> Result<(), String> {
    let command = match command {
        "home" => "docs",
        "issues" => "bugs",
        name => name,
    };
    let package_args = super::workspaces::package_args(args)?;
    let (cfg, fields) = super::config::parse_project_options(
        &package_args,
        super::workspaces::explicit_switch(args),
        None,
        None,
    )?;
    super::config::log_discovery(&cfg);
    // PackageUrlCommand resolves even an explicit dot relative to the project.
    // Only a request without positional packages expands member paths.
    let prefix = cfg
        .path(modpkg_config::Source::Project)
        .and_then(Path::parent)
        .unwrap_or(Path::new("."));
    let targets = if fields.is_empty() {
        let selected = super::workspaces::select_for_package(args, &cfg)?;
        allow_directory(&cfg)?;
        selected.map_or_else(|| vec![(None, prefix.to_owned())], |s| s.targets)
    } else {
        super::workspaces::requested(args, &cfg)?;
        Vec::new()
    };
    // PackageUrlCommand processes a manifest before fetching the next.
    // A later failure must not discard earlier plain-text output.
    let packages = targets
        .into_iter()
        .map(|(_, dir)| PackageJson::load(&dir).map(|p| p.content))
        .chain(fields.iter().map(|arg| metadata_at(&cfg, arg, prefix)));
    let mut result = None;
    for (index, pkg) in packages.enumerate() {
        let pkg = pkg?;
        let url = package_url(command, &pkg).map_err(|message| {
            let local = fields
                .get(index)
                .and_then(|s| s.strip_prefix("./").or_else(|| s.strip_prefix(".\\")));
            match local.or_else(|| pkg["name"].as_str()) {
                Some(id) => format!("{message}: {}", id.escape_default()),
                None => message,
            }
        })?;
        let Some(url) = crate::utils::open_url::open(&cfg, &url, false)? else {
            continue;
        };
        let name = pkg["name"].as_str().unwrap_or("undefined");
        let title = format!(
            "{} {command} available at the following URL",
            name.escape_default()
        );
        match crate::utils::open_url::message(&title, &url, json) {
            Value::String(text) => println!("{text}"),
            record => result = Some(record),
        }
    }
    // npm's JSON output buffer merges object results in request order.
    // Both URL fields are present on every record, so the last pair wins.
    if let Some(record) = result {
        println!(
            "{}",
            serde_json::to_string_pretty(&record).map_err(|e| e.to_string())?
        );
    }
    Ok(())
}
