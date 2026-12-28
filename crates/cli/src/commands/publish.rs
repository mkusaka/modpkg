//! Local directory and tarball subset of npm/cli lib/commands/publish.js.
mod registry;
use modpkg_config::oidc::publish::PublishSource;
use modpkg_libnpmpublish::{Options, PackageIdentity, publish_with_identity};
#[cfg(all(test, target_os = "linux"))]
mod exchange_tests;
use serde_json::Map;
use std::path::{Path, PathBuf};

pub fn publish(args: &[String], json: bool) -> Result<(), String> {
    execute(args, json, false)
}

// Diagnose a missing login before requiring an explicit upload destination.
// Never run lifecycle hooks or contact a registry to determine this error.
fn missing_login(root: &Path, config: &modpkg_config::Config) -> Option<String> {
    if !root.is_dir() || root.join("package.json").is_symlink() {
        return None;
    }
    let manifest = modpkg_package_json::PackageJson::load(root).ok()?.content;
    let name = manifest["name"].as_str()?;
    let raw = manifest["publishConfig"]["registry"]
        .as_str()
        .unwrap_or_else(|| config.registry_for(name));
    if !modpkg_npm_registry_fetch::public_metadata(raw, config).ok()? {
        return None;
    }
    // Keep userinfo, paths and query parameters out of diagnostics.
    let origin = url::Url::parse(raw).ok()?.origin().ascii_serialization();
    let slash = if raw.ends_with('/') { "/" } else { "" };
    Some(format!(
        "ENEEDAUTH: This command requires you to be logged in to {origin}{slash}"
    ))
}

pub(super) fn execute(args: &[String], json: bool, stage: bool) -> Result<(), String> {
    execute_with_source(args, json, stage, None)
}

// Check the identity in a disposable configuration. This path never
// receives an upload target and returns no reusable credentials.
fn check_preview_exchange(
    source: &dyn PublishSource,
    registry: &str,
    name: &str,
    config: &modpkg_config::Config,
) -> Result<bool, String> {
    use modpkg_config::oidc::{Exchange, Options, SharedConfig};

    let publisher = source.publisher(registry, name, config)?;
    let isolated = SharedConfig::new(config.clone().into());
    let mut exchange = Exchange::default();
    Ok(exchange.publish(
        &isolated,
        &Options::default(),
        registry,
        source.identity(),
        source.sigstore_available(),
        publisher.as_ref(),
    ))
}

fn preview_identity(
    source: Option<&dyn PublishSource>,
    registry: &str,
    config: &modpkg_config::Config,
) {
    if let Some(source) = source {
        source.preview(registry);
        return;
    }
    if registry.trim_end_matches('/')
        != modpkg_npm_registry_fetch::oidc::REGISTRY.trim_end_matches('/')
    {
        return;
    }
    // Preview only needs to know whether the credential fields are set.
    // Keep these placeholders out of the upload path.
    let read = |key: &str| {
        if key == "ACTIONS_ID_TOKEN_REQUEST_URL" {
            std::env::var(key).ok()
        } else {
            std::env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(|_| "present".to_owned())
        }
    };
    if let Some(ci) = modpkg_config::oidc::ci::Ci::detect(
        read,
        modpkg_npm_registry_fetch::oidc::Npm::new(config.get("loglevel")),
    ) {
        ci.preview(registry);
    }
}

fn execute_with_source(
    args: &[String],
    json: bool,
    stage: bool,
    source: Option<&dyn PublishSource>,
) -> Result<(), String> {
    #[cfg(feature = "sigstore-tuf")]
    let (mut certificate_identity, mut certificate_issuer) = (None, None);
    let mut registry = None;
    let mut scoped = None;
    let mut cli = std::collections::BTreeMap::new();
    let mut offline = false;
    let selection = super::workspaces::select(args)?;
    let mut opts = Options {
        stage,
        foreground: !json,
        ..Default::default()
    };
    let mut dir = None;
    let mut iter = selection.args.iter();
    let mut silent = false;
    let mut preview = false;
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--dry-run" | "--dry-run=true" => preview = true,
            "--provenance" | "--provenance=true" | "--no-provenance" | "--provenance=false" => {
                cli.insert(
                    "provenance".into(),
                    matches!(arg.as_str(), "--provenance" | "--provenance=true").to_string(),
                );
            }
            #[cfg(feature = "sigstore-tuf")]
            s if s.starts_with("--provenance-identity=") && certificate_identity.is_none() => {
                certificate_identity = s.strip_prefix("--provenance-identity=");
            }
            #[cfg(feature = "sigstore-tuf")]
            s if s.starts_with("--provenance-issuer=") && certificate_issuer.is_none() => {
                certificate_issuer = s.strip_prefix("--provenance-issuer=");
            }
            "--provenance-file" => {
                opts.provenance_file = Some(
                    iter.next()
                        .filter(|s| !s.is_empty() && !s.starts_with('-'))
                        .ok_or("EUSAGE: missing provenance file")?
                        .into(),
                );
            }
            s if s.starts_with("--provenance-file=") && s.len() > "--provenance-file=".len() => {
                opts.provenance_file = Some(s["--provenance-file=".len()..].into());
            }
            "--otp" if !stage => {
                let otp = iter
                    .next()
                    .filter(|v| !v.starts_with('-') && !v.is_empty())
                    .ok_or("EUSAGE: missing OTP")?;
                cli.insert("otp".into(), otp.clone());
            }
            s if !stage && s.starts_with("--otp=") && s.len() > 6 => {
                cli.insert("otp".into(), s[6..].into());
            }
            "--global-ignore-file" => {
                opts.global_ignore_file = Some(
                    iter.next()
                        .filter(|v| !v.starts_with('-'))
                        .ok_or("EUSAGE: missing global ignore file")?
                        .into(),
                )
            }
            s if s.starts_with("--global-ignore-file=") => {
                opts.global_ignore_file = Some(s["--global-ignore-file=".len()..].into())
            }
            "--ignore-scripts" => opts.ignore_scripts = true,
            "--offline" => offline = true,
            "--color" | "--color=always" | "--color=true" | "--no-color" | "--color=false" => {
                cli.insert(
                    "color".into(),
                    (!matches!(arg.as_str(), "--no-color" | "--color=false")).to_string(),
                );
            }
            "--foreground-scripts"
            | "--foreground-scripts=true"
            | "--no-foreground-scripts"
            | "--foreground-scripts=false" => {
                cli.insert(
                    "foreground-scripts".into(),
                    matches!(
                        arg.as_str(),
                        "--foreground-scripts" | "--foreground-scripts=true"
                    )
                    .to_string(),
                );
            }
            "--unicode" | "--no-unicode" => {
                cli.insert("unicode".into(), (arg == "--unicode").to_string());
            }
            "--script-shell" | "--allow-directory" => {
                let value = iter
                    .next()
                    .filter(|s| !s.starts_with('-'))
                    .ok_or_else(|| format!("EUSAGE: missing value for {arg}"))?;
                cli.insert(arg[2..].into(), value.clone());
            }
            s if s.starts_with("--script-shell=") || s.starts_with("--allow-directory=") => {
                let (k, v) = s[2..].split_once('=').unwrap();
                cli.insert(k.into(), v.into());
            }
            "--force" | "--force=true" => opts.force = true,
            "--no-force" | "--force=false" => opts.force = false,
            "--silent" | "-s" => silent = true,
            s if s.starts_with("--@") => {
                let (key, value) = match s[2..].split_once('=') {
                    Some(pair) => pair,
                    None => (
                        &s[2..],
                        iter.next()
                            .filter(|s| !s.starts_with('-'))
                            .ok_or("EUSAGE: missing scoped registry")?
                            .as_str(),
                    ),
                };
                let scope = key
                    .strip_suffix(":registry")
                    .filter(|key| {
                        key.len() > 1
                            && key[1..].bytes().all(|b| {
                                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')
                            })
                    })
                    .ok_or("EUSAGE: expected --@scope:registry")?;
                if scoped.is_some() || value.is_empty() {
                    return Err("EUSAGE: expected one scoped registry".into());
                }
                scoped = Some((scope.to_owned(), value.to_owned()));
            }
            "--tag" | "--access" | "--registry" => {
                let value = iter
                    .next()
                    .filter(|v| !v.starts_with('-'))
                    .ok_or_else(|| format!("EUSAGE: expected value for {arg}"))?
                    .clone();
                if arg == "--tag" {
                    opts.tag = Some(value)
                } else if arg == "--access" {
                    opts.access = Some(value)
                } else {
                    registry = Some(value)
                }
            }
            s if s.starts_with("--tag=") => opts.tag = Some(s["--tag=".len()..].into()),
            s if s.starts_with("--access=") => opts.access = Some(s["--access=".len()..].into()),
            s if s.starts_with("--registry=") => {
                registry = Some(s["--registry=".len()..].to_owned())
            }
            s if !s.starts_with('-') && dir.is_none() => dir = Some(s),
            _ => return Err("EUSAGE: mod publish [directory] (--dry-run | --registry url)".into()),
        }
    }
    if let Some((scope, value)) = scoped {
        if registry.is_some() || selection.targets.iter().any(|(name, _)| name.is_some()) {
            return Err("EUSAGE: use one registry for a single scoped directory".into());
        }
        cli.insert(format!("{scope}:registry"), value.clone());
        opts.registry_scope = Some(scope);
        registry = Some(value);
    }
    if let Some(value) = &registry {
        cli.insert("registry".into(), value.clone());
    }
    let config = modpkg_config::Config::load_with_cli(std::path::Path::new("."), &cli)
        .map_err(|_| "Invalid publish configuration")?;
    if opts.global_ignore_file.is_none() {
        opts.global_ignore_file = config
            .get("global-ignore-file")
            .filter(|v| !v.is_empty())
            .map(Into::into);
    }
    opts.script_shell = config
        .get("script-shell")
        .filter(|v| !matches!(*v, "" | "null"))
        .map(PathBuf::from);
    if let Some(value) = config.get("foreground-scripts") {
        opts.foreground = value == "true";
    }
    let unicode = config.get("unicode").map_or_else(
        || std::env::var("LANG").is_ok_and(|s| s.to_ascii_lowercase().contains("utf")),
        |s| s == "true",
    );
    opts.default_tag = config.get("tag").map(String::from);
    opts.default_access = config
        .get("access")
        .filter(|v| !matches!(*v, "" | "null"))
        .map(String::from);
    silent |= config.get("loglevel") == Some("silent");
    if opts.foreground
        && !silent
        && !json
        && !stage
        && !matches!(config.get("loglevel"), Some("warn" | "error"))
    {
        opts.script_notice = Some(|line| {
            let clean: String = line.chars().filter(|c| !c.is_control()).collect();
            let safe = crate::utils::error_message::redact(&clean);
            eprintln!("mod notice run {safe}");
        });
    }
    opts.ignore_scripts |= config.get("ignore-scripts") == Some("true");
    match config.get("dry-run") {
        Some("true") => preview = true,
        Some("false") | None => (),
        _ => return Err("EUSAGE: invalid dry-run setting".into()),
    }
    opts.provenance = config.get("provenance") == Some("true");
    if opts.provenance && opts.provenance_file.is_some() {
        return Err("EUSAGE: provenance and provenance-file cannot be used together".into());
    }
    let explicit = registry.is_some();
    if !preview {
        if !explicit
            && !selection.targets.iter().any(|(name, _)| name.is_some())
            && Path::new(dir.unwrap_or(".")).is_dir()
            && !opts.provenance
            && opts.provenance_file.is_none()
        {
            registry = modpkg_libnpmpublish::user_registry(&config).map(str::to_owned);
        }
        if registry.is_none() {
            if !selection.targets.iter().any(|(name, _)| name.is_some())
                && let Some(error) = missing_login(Path::new(dir.unwrap_or(".")), &config)
            {
                return Err(error);
            }
            return Err("ENOTSUP: use --dry-run or specify --registry explicitly".into());
        }
        if offline
            || (stage && opts.force)
            || (stage && selection.targets.iter().any(|(name, _)| name.is_some()))
        {
            return Err(
                "ENOTSUP: offline uploads, forced staging and staged workspace uploads are unavailable".into(),
            );
        }
    }
    let upload = registry
        .as_deref()
        .filter(|_| !preview)
        .map(|url| (url, &config));
    let use_workspaces =
        dir.is_none_or(|d| d == ".") && selection.targets.iter().any(|(name, _)| name.is_some());
    let targets = if use_workspaces {
        opts.workspace_prefix = selection.workspace_prefix;
        selection.targets
    } else {
        vec![(None, PathBuf::from(dir.unwrap_or(".")))]
    };
    let paths = targets
        .iter()
        .map(|(_, path)| {
            if path.is_symlink() && path.is_file() {
                return Err("Refusing a symlinked archive".to_owned());
            }
            path.canonicalize().map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    // Only caller-provided values can select the signing identity and issuer.
    // A preview must never refresh trust metadata or authorize a publication.
    #[cfg(feature = "sigstore-tuf")]
    if certificate_identity.is_some() || certificate_issuer.is_some() {
        use modpkg_libnpmpublish::provenance::{Build, Signing, Supplied};

        let (Some(identity), Some(issuer)) = (certificate_identity, certificate_issuer) else {
            return Err(
                "EUSAGE: expected --provenance-identity and --provenance-issuer together".into(),
            );
        };
        if preview
            || stage
            || use_workspaces
            || opts.registry_scope.is_some()
            || !registry
                .as_deref()
                .is_some_and(|raw| raw.starts_with("https://"))
        {
            return Err("EUSAGE: verified provenance requires one direct HTTPS publish".into());
        }
        if explicit
            && !opts.provenance
            && opts.provenance_file.is_none()
            && paths.len() == 1
            && paths[0].is_dir()
            && paths[0] == Path::new(".").canonicalize().map_err(|e| e.to_string())?
        {
            if paths[0].join("package.json").is_symlink() {
                return Err("Refusing symlinked package.json".into());
            }
            let package = modpkg_package_json::PackageJson::load(&paths[0])?;
            opts.provenance_file =
                modpkg_libnpmpublish::provenance::selected_file(&paths[0], None, &package.content)?
                    .map(Path::to_path_buf);
        }
        if let Some(path) = opts.provenance_file.as_deref() {
            let root = super::audit::sigstore_trusted_root(config.offline())?;
            opts.supplied_provenance = Some(Supplied::load(path, &root, identity, issuer)?);
        } else {
            if !opts.provenance
                || config.source("provenance") != Some(modpkg_config::Source::Cli)
                || opts.access.as_deref() != Some("public")
                || opts.force
                || registry.as_deref().map(|s| s.trim_end_matches('/'))
                    != Some("https://registry.npmjs.org")
                || config.get("cafile").is_some()
                || config.interpolated("registry")
                || paths.len() != 1
                || !paths[0].is_dir()
            {
                return Err("EUSAGE: signing requires --provenance --access=public and an explicit npm registry".into());
            }
            let build = match (
                std::env::var("GITHUB_ACTIONS").as_deref(),
                std::env::var("GITLAB_CI").as_deref(),
            ) {
                (Ok("true"), Err(_)) => Build::Github,
                (Err(_), Ok("true")) => Build::Gitlab,
                _ => return Err("EUSAGE: expected GitHub Actions or GitLab CI".into()),
            };
            let root = super::audit::sigstore_trusted_root(config.offline())?;
            opts.signing = Some(Signing::new(build, &root, identity, issuer)?);
        }
    }
    if upload.is_some() {
        // Record the local Node runtime only when available. Publishing
        // remains native and does not require an npm installation.
        opts.node_version = super::run_script::engines::node_runtime().map(str::to_owned);
        opts.npm_version = Some(super::script_env::NPM_VERSION.into());
    }
    // A dry run may verify CI identity only for an explicit destination.
    // A package manifest or npmrc alone cannot initiate an exchange.
    let check_identity = preview
        && explicit
        && !offline
        && !config.offline()
        && !stage
        && !use_workspaces
        && opts.registry_scope.is_none()
        && paths.len() == 1
        && paths[0].is_dir();
    let ci = if explicit
        && source.is_none()
        && opts.registry_scope.is_none()
        && (upload.is_some() || check_identity)
        && registry.as_deref().is_some_and(|url| {
            matches!(
                url,
                "https://registry.npmjs.org" | "https://registry.npmjs.org/"
            )
        })
        && !config.offline()
        && !config.interpolated("registry")
        && config.get("cafile").is_none()
        && paths.iter().all(|path| path.is_dir())
    {
        modpkg_config::oidc::ci::Ci::detect(
            |key| std::env::var(key).ok(),
            modpkg_npm_registry_fetch::oidc::Npm::new(config.get("loglevel")),
        )
    } else {
        None
    };
    let source = source.or_else(|| ci.as_ref().map(|value| value as &dyn PublishSource));
    // The preview and upload paths never share exchanged credentials.
    let preview_source = source;
    let source = source.filter(|_| {
        upload.is_some_and(|(url, _)| url.starts_with("https://"))
            && opts.registry_scope.is_none()
            && (!opts.provenance || opts.signs())
            && (opts.provenance_file.is_none() || opts.verifies_file())
            && paths.iter().all(|p| p.is_dir())
    });
    let preflight = if source.is_some() {
        modpkg_libnpmpublish::preflight_workspace_for_exchange
    } else {
        modpkg_libnpmpublish::preflight_workspace
    };
    let mut excluded = vec![false; paths.len()];
    if let (Some(destination), Some(prefix)) = (upload, &opts.workspace_prefix) {
        let prefix = prefix.canonicalize().map_err(|e| e.to_string())?;
        for (i, ((name, _), root)) in targets.iter().zip(&paths).enumerate() {
            if !root.starts_with(&prefix) {
                return Err("Refusing workspace outside project".into());
            }
            let name = name.as_deref().ok_or("Missing workspace name")?;
            excluded[i] = !preflight(root, name, &opts, destination)?;
        }
    }
    let color = matches!(config.get("color"), Some("true" | "always"));
    let label = if stage {
        "stage"
    } else if color {
        "\x1b[94mpublish\x1b[39m"
    } else {
        "publish"
    };
    let mut result = Map::new();
    for (i, ((workspace, _), root)) in targets.iter().zip(&paths).enumerate() {
        let skip = || {
            if !silent {
                let name = workspace.as_deref().unwrap_or_default();
                if color {
                    eprintln!(
                        "mod warn {label} Skipping workspace \x1b[36m{name}\x1b[39m, marked as \x1b[1mprivate\x1b[22m"
                    );
                } else {
                    eprintln!("mod warn {label} Skipping workspace {name}, marked as private");
                }
            }
        };
        if excluded[i] {
            skip();
            continue;
        }
        if i > 0
            && let (Some(destination), Some(name)) = (upload, workspace)
            && !preflight(root, name, &opts, destination)?
        {
            skip();
            continue;
        }
        let published = if let (Some(source), Some((raw, config))) = (source, upload) {
            if root.join("package.json").is_symlink() {
                return Err("Refusing symlinked package.json".into());
            }
            let manifest = modpkg_package_json::PackageJson::load(root)?.content;
            let name = workspace
                .as_deref()
                .or_else(|| manifest["name"].as_str())
                .ok_or("Missing package name")?;
            let publisher = source.publisher(raw, name, config)?;
            publish_with_identity(
                root,
                &opts,
                &paths,
                (raw, config),
                PackageIdentity {
                    name,
                    identity: source.identity(),
                    sigstore_available: source.sigstore_available(),
                    publisher: publisher.as_ref(),
                },
            )
        } else {
            modpkg_libnpmpublish::publish(root, &opts, &paths, upload)
        };
        let data = match published {
            Err(e) if workspace.is_some() && e.starts_with("EPRIVATE") => {
                skip();
                continue;
            }
            out => out?,
        };
        let package_name = data.contents["name"]
            .as_str()
            .ok_or("Missing package name")?;
        let raw = registry::selected(
            registry.as_deref(),
            data.publish_registry.as_deref(),
            &config,
            package_name,
        );
        let checked = if check_identity
            && registry.as_deref() == Some(raw)
            && raw.starts_with("https://")
            && let Some(provider) = preview_source
        {
            check_preview_exchange(provider, raw, package_name, &config)?
        } else {
            if preview && !silent && root.is_dir() && opts.registry_scope.is_none() {
                preview_identity(preview_source, raw, &config);
            }
            false
        };
        if !silent {
            for warning in data.config_warnings {
                eprintln!("mod warn {label} {warning}");
            }
            if !data.changes.is_empty() {
                eprintln!(
                    "mod warn {label} mod auto-corrected some errors in your package.json when publishing.  Please run \"mod pkg fix\" to address these errors."
                );
                eprintln!("mod warn {label} errors corrected:");
                for message in data.changes {
                    // Avoid echoing credentials embedded in repository URLs.
                    let message = if message.contains(['@', '?', '#']) {
                        "\"repository.url\" was normalized"
                    } else {
                        &message
                    };
                    eprintln!("mod warn {label} {message}");
                }
            }
            if !json {
                super::pack::notices::report(&data.contents, unicode);
            }
            let origin = url::Url::parse(raw)
                .ok()
                .filter(|url| matches!(url.scheme(), "http" | "https"))
                .map(|url| format!("{}/", url.origin().ascii_serialization()))
                .unwrap_or_else(|| "configured registry".into());
            if preview
                && !checked
                && modpkg_npm_registry_fetch::public_metadata(raw, &config).unwrap_or(false)
            {
                eprintln!(
                    "mod warn {label} This command requires you to be logged in to {origin} (dry-run)"
                );
            }
            let suffix = if preview { " (dry-run)" } else { "" };
            let verb = if stage { "Staging" } else { "Publishing" };
            eprintln!(
                "mod notice {verb} to {origin} with tag {} and {} access{suffix}",
                data.tag, data.access
            );
        }
        if json {
            result.insert(package_name.into(), data.contents);
        } else if !silent {
            let id = data.contents["id"].as_str().unwrap_or_default();
            println!("{}", registry::summary(&data.contents, stage));
            if stage {
                eprintln!(
                    "mod notice stage package {id} has been staged with tag {}",
                    data.tag
                );
            }
        }
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&result).unwrap())
    }
    Ok(())
}
