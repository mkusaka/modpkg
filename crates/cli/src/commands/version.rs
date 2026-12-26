//! npm/cli lib/commands/version.js, local package.
use modpkg_libnpmversion::Options;
use modpkg_package_json::PackageJson;
use serde_json::json;

pub fn version(args: &[String], json: bool) -> Result<(), String> {
    let root = super::prefix::local_prefix()?;
    let mut options = Options::default();
    let mut requested = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--no-git-tag-version" | "--git-tag-version=false" => options.git_tag_version = false,
            "--git-tag-version" | "--git-tag-version=true" => options.git_tag_version = true,
            "--ignore-scripts" => options.ignore_scripts = true,
            "--allow-same-version" => options.allow_same_version = true,
            "--no-commit-hooks" => options.commit_hooks = false,
            "--preid" | "--tag-version-prefix" | "-m" | "--message" => {
                let value = iter
                    .next()
                    .ok_or_else(|| format!("EUSAGE: expected value for {arg}"))?
                    .clone();
                match arg.as_str() {
                    "--preid" => options.preid = value,
                    "--tag-version-prefix" => options.tag_version_prefix = value,
                    _ => options.message = value,
                }
            }
            s if s.starts_with("--preid=") => options.preid = s["--preid=".len()..].into(),
            s if s.starts_with("--tag-version-prefix=") => {
                options.tag_version_prefix = s["--tag-version-prefix=".len()..].into()
            }
            s if s.starts_with("--message=") => options.message = s["--message=".len()..].into(),
            s if s.starts_with('-') => {
                return Err(format!("EUSAGE: unsupported version option {s}"));
            }
            s if requested.is_none() => requested = Some(s),
            _ => return Err("EUSAGE: expected one version".into()),
        }
    }
    if let Some(requested) = requested {
        let new = modpkg_libnpmversion::version(&root, requested, &options)?;
        println!("{}{new}", options.tag_version_prefix);
    } else {
        let mut result = json!({});
        if let Ok(pkg) = PackageJson::load(&root)
            && let (Some(name), Some(version)) = (
                pkg.content["name"].as_str(),
                pkg.content["version"].as_str(),
            )
        {
            result[name] = version.into();
        }
        result["mod"] = env!("CARGO_PKG_VERSION").into();
        if json {
            println!("{result:#}")
        } else {
            for (name, version) in result.as_object().unwrap() {
                println!("{name}: {}", version.as_str().unwrap_or_default());
            }
        }
    }
    Ok(())
}
