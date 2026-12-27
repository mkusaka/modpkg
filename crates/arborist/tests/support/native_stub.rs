use serde_json::{json, Value};
use std::{fs, path::Path};

// Shadow node-gyp with a local recorder. No compilation or network access.
pub fn native_stub(dir: &Path) {
    fs::write(dir.join("binding.gyp"), "{}").unwrap();
    // CJS ignores a damaged package.json when selecting the module format.
    fs::write(
        dir.join("probe.cjs"),
        r#"const env = process.env
        const keys = ['dev', 'optional', 'peer', 'dev_optional', 'integrity', 'resolved', 'json']
        const pkg = Object.fromEntries(keys.map(k => [k, env['npm_package_' + k] ?? null]))
        require('fs').writeFileSync('probe.json', JSON.stringify({
            args: process.argv.slice(2), event: env.npm_lifecycle_event,
            script: env.npm_lifecycle_script, pkg
        }))"#,
    )
    .unwrap();
    let bin = dir.join("node_modules/.bin");
    fs::create_dir_all(&bin).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let shim = bin.join("node-gyp");
        fs::write(&shim, "#!/bin/sh\nexec node probe.cjs \"$@\"\n").unwrap();
        fs::set_permissions(shim, fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    {
        let shim = "@node probe.cjs %*\r\n";
        fs::write(bin.join("node-gyp.cmd"), shim).unwrap();
        fs::write(dir.join("node-gyp.cmd"), shim).unwrap();
    }
}

pub fn assert_native(dir: &Path) {
    let raw = fs::read(dir.join("probe.json")).unwrap();
    let probe: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(probe["args"], json!(["rebuild"]));
    assert_eq!(probe["event"], "install");
    assert_eq!(probe["script"], "node-gyp rebuild");
    let path = Path::new(probe["pkg"]["json"].as_str().unwrap());
    // The lifecycle variable names the manifest even after its removal.
    assert_eq!(path.file_name().unwrap(), "package.json");
    assert_eq!(
        path.parent().unwrap().canonicalize().unwrap(),
        dir.canonicalize().unwrap()
    );
}
