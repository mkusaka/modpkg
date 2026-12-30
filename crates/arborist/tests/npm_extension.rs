//! npm/cli workspaces/arborist/test/npm-extension.js. The only authorized
//! extensions here are synthetic modules written into isolated temporary roots.
use modpkg_arborist::npm_extension::{discover, hash_file, NpmExtension, EXTENSION_POINT};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::{tempdir, TempDir};

fn node() -> PathBuf {
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .filter(|p| p.is_absolute())
        .map(|p| p.join(name))
        .find(|p| p.is_file())
        .expect("Node is required to exercise the JS extension ABI")
}

fn module(format: &str, source: &str) -> (NpmExtension, TempDir) {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join(format!(".npm-extension.{format}")), source).unwrap();
    (NpmExtension::new(dir.path(), None).unwrap(), dir)
}
fn loaded(format: &str, body: &str) -> (NpmExtension, TempDir) {
    let function = format!("function transformManifest(pkg, context) {{\n{body}\n}}");
    let source = if format == "mjs" {
        format!("export {function}")
    } else {
        format!("{function}\nmodule.exports={{transformManifest}}")
    };
    let (mut extension, dir) = module(format, &source);
    extension.load_trusted(&node()).unwrap();
    (extension, dir)
}
fn foo() -> Value {
    json!({"name":"foo","version":"1.0.0","_integrity":"sha512-shared"})
}

#[test]
fn discovery() {
    let d = tempdir().unwrap();
    let root = d.path();
    assert!(discover(root, None).unwrap().is_none());
    for format in ["mjs", "cjs"] {
        let file = root.join(format!(".npm-extension.{format}"));
        fs::write(&file, "throw Error('must not run')").unwrap();
        let source = discover(root, None).unwrap().unwrap();
        assert_eq!(source.path, fs::canonicalize(&file).unwrap());
        assert_eq!(source.format, format);
        fs::remove_file(file).unwrap();
    }
    fs::write(root.join(".npm-extension.mjs"), "").unwrap();
    fs::write(root.join(".npm-extension.cjs"), "").unwrap();
    assert_eq!(discover(root, None).unwrap_err().code, "ENPMEXTENSIONDUP");
    fs::create_dir(root.join("tools")).unwrap();
    fs::write(root.join("tools/ext.mjs"), "").unwrap();
    assert_eq!(
        discover(root, Some(Path::new("tools/ext.mjs")))
            .unwrap()
            .unwrap()
            .format,
        "mjs"
    );
    // npm/cli 7acc3775 lib/npm-extension.js discover reports the
    // configured spelling, checking the project boundary before format.
    for (bad, reason) in [
        ("../escape.mjs", "must resolve inside the project root"),
        ("../escape.js", "must resolve inside the project root"),
        ("tools/ext.js", "must use a .mjs or .cjs extension"),
        ("tools/missing.mjs", "was not found"),
    ] {
        let error = discover(root, Some(Path::new(bad))).unwrap_err();
        assert_eq!(error.code, "ENPMEXTENSIONPATH");
        assert_eq!(error.message, format!("extension-file \"{bad}\" {reason}"));
    }
    fs::remove_file(root.join(".npm-extension.mjs")).unwrap();
    fs::create_dir(root.join(".npm-extension.mjs")).unwrap();
    assert_eq!(discover(root, None).unwrap_err().code, "EISDIR");
}

#[cfg(unix)]
#[test]
fn reject_links_and_changed_source() {
    use std::os::unix::fs::symlink;
    let (mut ext, d) = module("mjs", "export function transformManifest(pkg){return pkg}");
    let file = d.path().join(".npm-extension.mjs");
    fs::write(&file, "throw Error('changed')").unwrap();
    assert_eq!(
        ext.load_trusted(&node()).unwrap_err().code,
        "ENPMEXTENSIONPATH"
    );
    fs::remove_file(&file).unwrap();
    symlink("missing", &file).unwrap();
    assert_eq!(
        discover(d.path(), None).unwrap_err().code,
        "ENPMEXTENSIONPATH"
    );
    symlink("missing", d.path().join("tools")).unwrap();
    assert_eq!(
        discover(d.path(), Some(Path::new("tools/a.mjs")))
            .unwrap_err()
            .code,
        "ENPMEXTENSIONPATH"
    );
}
#[test]
fn format_tagged_hash() {
    let bytes = b"export function transformManifest (p) { return p }";
    let hash = hash_file("mjs", bytes).unwrap();
    assert!(hash.starts_with("sha512-"));
    assert_eq!(hash, hash_file("mjs", bytes).unwrap());
    assert_ne!(hash, hash_file("cjs", bytes).unwrap());
}

#[test]
fn no_root() {
    assert!(NpmExtension::default().source().is_none());
}
#[test]
fn esm_default() {
    let (mut ext, _dir) = module(
        "mjs",
        "export default { transformManifest(pkg){pkg.dependencies={d:'1'};return pkg} }",
    );
    ext.load_trusted(&node()).unwrap();
    assert_eq!(
        ext.apply(&foo(), true).unwrap().unwrap().applied["dependencies"],
        json!(["d"])
    );
}
#[test]
fn source_identity() {
    let (mut ext, _dir) = loaded("cjs", "pkg.dependencies={d:pkg._resolved}; return pkg");
    for key in ["a", "b", "a"] {
        let source = format!("git+ssh://host/{key}.git#abc");
        let result = ext
            .apply(&json!({"name":"g","_resolved":source}), true)
            .unwrap()
            .unwrap();
        assert_eq!(result.applied["dependencies"], json!(["d"]));
        assert_eq!(result.pkg["dependencies"]["d"], source);
    }
}

#[test]
fn unnamed_skipped() {
    let (mut ext, _dir) = loaded("mjs", "pkg.dependencies={d:'1'};return pkg");
    assert!(ext
        .apply(&json!({"version":"1.0.0"}), true)
        .unwrap()
        .is_none());
}

#[test]
fn bad_export() {
    let (mut ext, _dir) = module("mjs", "export const transformManifest = 5");
    assert!(ext.source().unwrap().hash.starts_with("sha512-"));
    assert_eq!(
        ext.load_trusted(&node()).unwrap_err().code,
        "ENPMEXTENSIONSHAPE"
    );
    assert_eq!(
        ext.apply(&foo(), true).unwrap_err().code,
        "ENPMEXTENSIONLOAD"
    );
}

#[test]
fn missing_extension() {
    let dir = tempdir().unwrap();
    let mut ext = NpmExtension::new(dir.path(), None).unwrap();
    ext.load_trusted(&node()).unwrap();
    assert!(ext.apply(&foo(), true).unwrap().is_none());
}

#[test]
fn cjs_dependency() {
    let(mut ext,_dir)=loaded("cjs","if(context.extensionPoint !== 'transformManifest' || context.root !== process.cwd())throw Error('context');if(pkg.name==='foo'){pkg.dependencies={bar:'^2.0.0'};context.log('added bar')}return pkg");
    let r = ext.apply(&foo(), true).unwrap().unwrap();
    assert_eq!(r.pkg["dependencies"], json!({"bar":"^2.0.0"}));
    assert_eq!(
        r.applied,
        json!({"extensionPoint":EXTENSION_POINT,"dependencies":["bar"]})
    );
    assert!(ext
        .apply(&json!({"name":"other","version":"1.0.0"}), true)
        .unwrap()
        .is_none());
}
#[test]
fn optional_peer_meta() {
    let(mut ext,_dir)=loaded("mjs","pkg.peerDependencies={react:'>=18','@types/react':'*'};pkg.peerDependenciesMeta={'@types/react':{optional:true}};return pkg");
    let r = ext
        .apply(&json!({"name":"widget","version":"2.0.0"}), true)
        .unwrap()
        .unwrap();
    assert_eq!(
        r.applied,
        json!({"extensionPoint":"transformManifest","peerDependencies":["@types/react","react"],"peerDependenciesMeta":["@types/react"]})
    );
}
#[test]
fn replace_delete() {
    let(mut ext,_dir)=loaded("cjs","if(pkg.name==='rep')pkg.dependencies.dep='^9.0.0';else delete pkg.dependencies.gone;return pkg");
    for (name, before, after, field) in [
        (
            "rep",
            json!({"dep":"^1.0.0"}),
            json!({"dep":"^9.0.0"}),
            "dep",
        ),
        (
            "del",
            json!({"gone":"1","keep":"2"}),
            json!({"keep":"2"}),
            "gone",
        ),
    ] {
        let r = ext
            .apply(
                &json!({"name":name,"version":"1.0.0","dependencies":before}),
                true,
            )
            .unwrap()
            .unwrap();
        assert_eq!(r.pkg["dependencies"], after);
        assert_eq!(r.applied["dependencies"], json!([field]));
    }
}
#[test]
fn no_change() {
    let (mut ext, _dir) = loaded("mjs", "return pkg");
    assert!(ext.apply(&foo(), true).unwrap().is_none());
}
#[test]
fn cache_isolation() {
    let(mut ext,_dir)=loaded("cjs","globalThis.count=(globalThis.count||0)+1;pkg.dependencies={added:String(globalThis.count)};return pkg");
    let mut a = ext.apply(&foo(), true).unwrap().unwrap();
    a.pkg["dependencies"]["added"] = json!("mutated");
    let b = ext.apply(&foo(), true).unwrap().unwrap();
    assert_eq!(b.pkg["dependencies"]["added"], "1");
    let other = json!({"name":"foo","version":"1.0.0","_integrity":"sha512-other"});
    for (memo, value) in [(false, "2"), (true, "3"), (true, "3")] {
        assert_eq!(
            ext.apply(&other, memo).unwrap().unwrap().pkg["dependencies"]["added"],
            value
        );
    }
}
#[test]
fn invalid_output() {
    for (body, code) in [
        ("return null", "ENPMEXTENSIONRETURN"),
        ("return 5", "ENPMEXTENSIONRETURN"),
        ("return []", "ENPMEXTENSIONRETURN"),
        ("return Promise.resolve(pkg)", "ENPMEXTENSIONRETURN"),
        ("pkg.scripts={build:'x'};return pkg", "ENPMEXTENSIONFIELD"),
        (
            "return {name:pkg.name,version:pkg.version,scripts:{build:'x'}}",
            "ENPMEXTENSIONFIELD",
        ),
        ("pkg.dependencies='nope';return pkg", "ENPMEXTENSIONVALUE"),
        ("pkg.dependencies=null;return pkg", "ENPMEXTENSIONVALUE"),
        ("pkg.dependencies={x:null};return pkg", "ENPMEXTENSIONVALUE"),
        (
            "pkg.peerDependencies={p:'*'};pkg.peerDependenciesMeta={p:null};return pkg",
            "ENPMEXTENSIONVALUE",
        ),
        ("throw Error('boom')", "ENPMEXTENSIONTHROW"),
    ] {
        let (mut ext, _dir) = loaded("cjs", body);
        let mut input = foo();
        input["scripts"] = json!({});
        let error = ext.apply(&input, true).unwrap_err();
        assert_eq!(error.code, code, "{body}");
        assert!(error.message.contains("foo@1.0.0"), "{error:?}");
        assert!(error
            .message
            .starts_with(".npm-extension transformManifest"));
    }
}
#[test]
fn partial_overlay() {
    let(mut ext,_dir)=loaded("cjs","return {name:pkg.name,version:pkg.version,dependencies:{...pkg.dependencies,bar:'^2.0.0'}}");
    let input = json!({"name":"foo","version":"1.0.0","dependencies":{"keep":"1"},"scripts":{"build":"x"},"_integrity":"sha512-z"});
    let result = ext.apply(&input, true).unwrap().unwrap();
    assert_eq!(
        result.pkg["dependencies"],
        json!({"keep":"1","bar":"^2.0.0"})
    );
    assert_eq!(result.pkg["scripts"], input["scripts"]);
}
#[test]
fn provenance_isolation() {
    let (mut ext, _dir) = loaded("cjs", "pkg.dependencies={bar:'1'};return pkg");
    let mut first = ext.apply(&foo(), true).unwrap().unwrap();
    first.applied["dependencies"]
        .as_array_mut()
        .unwrap()
        .push(json!("mutated"));
    assert_eq!(
        ext.apply(&foo(), true).unwrap().unwrap().applied["dependencies"],
        json!(["bar"])
    );
}
#[test]
fn input_unchanged() {
    let (mut ext, _dir) = loaded("cjs", "pkg.dependencies={bar:'1'};return pkg");
    let input = json!({"name":"foo","version":"1.0.0","dependencies":{"keep":"2"}});
    ext.apply(&input, true).unwrap();
    assert_eq!(input["dependencies"], json!({"keep":"2"}));
}

// npm/cli 7acc3775 test/npm-extension.js "apply: rejects invalid
// transform output". Keep the field and entry that failed validation.
#[test]
fn invalid_transform_identifies_the_first_entry_and_package() {
    for (body, field) in [
        ("return {dependencies:null}", "dependencies"),
        (
            "return {optionalDependencies:{z:false,9:false}}",
            "optionalDependencies.9",
        ),
        (
            "return {peerDependenciesMeta:{x:null}}",
            "peerDependenciesMeta.x",
        ),
    ] {
        let (mut ext, _dir) = loaded("cjs", body);
        let error = ext.apply(&foo(), true).unwrap_err();
        assert_eq!(error.code, "ENPMEXTENSIONVALUE");
        assert_eq!(
            error.message,
            format!(
                ".npm-extension transformManifest set {field} to an invalid value on foo@1.0.0"
            )
        );
    }
}
