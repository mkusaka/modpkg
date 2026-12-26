//! Noninteractive new-package branch of npm init.
use modpkg_config::Config;
use modpkg_package_json::PackageJson;
use serde_json::json;
use std::env;
pub fn init(args: &[String], _json: bool) -> Result<(), String> {
    if !matches!(args,[arg] if arg=="-y"||arg=="--yes") {
        return Err("EUSAGE: mod init --yes".into());
    }
    let cwd = env::current_dir().map_err(|e| e.to_string())?;
    let file = cwd.join("package.json");
    if file.symlink_metadata().is_ok() {
        return Err("EEXIST: editing an existing project with init is not supported".into());
    }
    let cfg = Config::load(&cwd).map_err(|e| e.to_string())?;
    let name = cwd
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid package directory")?
        .to_ascii_lowercase()
        .replace(' ', "-");
    let mut pkg = PackageJson::create(&cwd);
    pkg.replace(json!({
       "name":name, "version":cfg.get("init-version").unwrap_or("1.0.0"),
       "description":"", "main":"index.js",
       "scripts":{"test":"echo \"Error: no test specified\" && exit 1"},
       "keywords":[], "type":cfg.get("init-type").unwrap_or("commonjs")
    }))?;
    let text = pkg.render()?;
    let mut out = tempfile::NamedTempFile::new_in(&cwd).map_err(|e| e.to_string())?;
    std::io::Write::write_all(&mut out, text.as_bytes()).map_err(|e| e.to_string())?;
    out.persist_noclobber(&file).map_err(|e| e.to_string())?;
    println!("Wrote to {}:\n\n{text}", file.display());
    Ok(())
}
