//! Local publish preflight, adapted from npm/cli workspaces/libnpmpublish
//! and lib/commands/publish.js. This crate does not send registry requests.
use modpkg_libnpmpack::{Options as PackOptions, Package};
use modpkg_node_semver::{SemVer, valid_range};
use modpkg_npm_package_arg::{Kind, resolve};
use modpkg_package_json::PackageJson;
use modpkg_run_script::{RunOptions, run_script_pkg};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct Options {
    pub tag: Option<String>,
    pub access: Option<String>,
    pub ignore_scripts: bool,
    pub foreground: bool,
    pub force: bool,
}

pub struct Preview {
    pub tag: String,
    pub access: String,
    pub contents: Value,
}

fn check_manifest(root: &Path, opts: &Options) -> Result<(Value, String, String), String> {
    if root.join("package.json").is_symlink() {
        return Err("Refusing symlinked package.json".into());
    }
    let manifest = PackageJson::load(root)?.content;
    if manifest["private"] == true {
        return Err("EPRIVATE: This package has been marked as private".into());
    }
    if manifest.get("packageExtensions").is_some() {
        return Err("EPACKAGEEXTENSIONS: packageExtensions is only honored at the project root and must not be published.".into());
    }
    let config = &manifest["publishConfig"];
    let explicit = opts.tag.as_deref().or_else(|| config["tag"].as_str());
    let tag = explicit.unwrap_or("latest");
    let access = opts
        .access
        .as_deref()
        .or_else(|| config["access"].as_str())
        .unwrap_or("default");
    let name = manifest["name"].as_str().ok_or("Missing package name")?;
    if valid_range(tag).is_some() {
        return Err(format!("Tag name must not be a valid SemVer range: {tag}"));
    }
    let spec = resolve(Some(name), tag, root).map_err(|e| e.to_string())?;
    if spec.kind != Kind::Tag {
        return Err("EINVALIDTAGNAME: invalid tag".into());
    }
    if !matches!(access, "public" | "restricted" | "default") {
        return Err("EUSAGE: invalid access level".into());
    }
    if access == "restricted" && spec.scope.is_none() {
        return Err("EUNSCOPED: Can't restrict access to unscoped packages.".into());
    }
    let version = SemVer::parse(
        manifest["version"]
            .as_str()
            .ok_or("Missing package version")?,
    )
    .map_err(|e| e.to_string())?;
    if !opts.force && !version.prerelease.is_empty() && explicit.is_none() {
        return Err(
            "You must specify a tag using --tag when publishing a prerelease version.".into(),
        );
    }
    let (tag, access) = (tag.to_owned(), access.to_owned());
    Ok((manifest, tag, access))
}

fn lifecycle(root: &Path, pkg: &Value, event: &str, opts: &Options) -> Result<(), String> {
    if opts.ignore_scripts {
        return Ok(());
    }
    let mut run = RunOptions::new(root, event);
    run.inherit = opts.foreground;
    run.env.insert("npm_config_dry_run".into(), "true".into());
    run.env.insert("npm_command".into(), "publish".into());
    let out = run_script_pkg(&run, pkg).map_err(|e| e.to_string())?;
    if out.code != 0 {
        return Err(format!("{event} failed with code {}", out.code));
    }
    Ok(())
}

pub fn dry_run(root: &Path, opts: &Options, workspaces: &[PathBuf]) -> Result<Preview, String> {
    let (manifest, _, _) = check_manifest(root, opts)?;
    lifecycle(root, &manifest, "prepublishOnly", opts)?;
    let package = Package::load(root).map_err(|e| e.to_string())?;
    let options = PackOptions {
        destination: root.to_owned(),
        dry_run: true,
        ignore_scripts: opts.ignore_scripts,
        foreground: opts.foreground,
    };
    let contents = package
        .pack_workspaces(&options, workspaces)
        .map_err(|e| e.to_string())?;
    // Hooks can change publishConfig or introduce forbidden project policy.
    let (manifest, tag, access) = check_manifest(root, opts)?;
    lifecycle(root, &manifest, "publish", opts)?;
    lifecycle(root, &manifest, "postpublish", opts)?;
    Ok(Preview {
        tag,
        access,
        contents,
    })
}
