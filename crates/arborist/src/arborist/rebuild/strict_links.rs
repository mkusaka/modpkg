//! In strict mode an existing linked dependency has to be inspectable
//! before it can be replaced. Reification already handles retirement and
//! rollback by staging the replacement tree.
use super::{io, Arborist, Error, Flags, Path, ReifyOptions, Tree};
use std::fs::Metadata;

fn failure(err: io::Error) -> Error {
    let code = match err.kind() {
        io::ErrorKind::PermissionDenied => "EACCES",
        io::ErrorKind::NotADirectory => "ENOTDIR",
        _ => "EIO",
    };
    Error::new(code, err.to_string())
}

pub(super) fn inspect(
    tree: &Tree,
    arb: &Arborist,
    options: ReifyOptions,
    mut lstat: impl FnMut(&Path) -> io::Result<Metadata>,
) -> Result<(), Error> {
    let flags = std::cell::OnceCell::new();
    for (location, node) in tree.inventory.iter() {
        if node.target.is_none()
            || !location.starts_with("node_modules/")
            || arb.outside_selection(location)
            || flags.get_or_init(|| tree.calc_dep_flags(Flags::default()))[location]
                .should_omit(options.omit)
        {
            continue;
        }
        super::super::reify::validate_parents(location, |_| true)?;
        // Never follow a linked ancestor into an unrelated directory.
        let mut path = arb.path.clone();
        let slot = arb.path.join(location);
        for part in location.split('/') {
            path.push(part);
            match lstat(&path) {
                Ok(meta) if meta.is_dir() || path == slot => {}
                Ok(meta) if meta.is_symlink() => {
                    return Err(Error::new("EINVALIDLOCATION", location))
                }
                Ok(_) => return Err(Error::new("ENOTDIR", location)),
                Err(err) if err.kind() == io::ErrorKind::NotFound => break,
                Err(err) => return Err(failure(err)),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    // npm/cli workspaces/arborist/test/arborist/rebuild.js:677 (ISC).
    #[test]
    fn strict_reify_reports_link_inspection_errors() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let project = json!({"name":"project","dependencies":{"other":"file:other"}});
        fs::write(root.join("package.json"), project.to_string()).unwrap();
        fs::create_dir(root.join("other")).unwrap();
        fs::write(
            root.join("other/package.json"),
            r#"{"name":"other","version":"1.0.0"}"#,
        )
        .unwrap();
        let arb = Arborist::new(root);
        let tree = arb
            .build_ideal_tree_at(project, None, &[], |_| panic!("unexpected fetch"))
            .unwrap();
        let strict = ReifyOptions {
            strict_allow_scripts: true,
            ..Default::default()
        };
        tree.preflight_scripts(&arb, strict).unwrap();
        let modules = root.join("node_modules");
        fs::create_dir(&modules).unwrap();
        let link = modules.join("other");
        let error = tree
            .preflight_scripts_with_lstat(&arb, strict, |path| {
                if path == link {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "cannot inspect link",
                    ));
                }
                path.symlink_metadata()
            })
            .unwrap_err();
        assert_eq!(error.code, "EACCES");
        assert_eq!(error.message, "cannot inspect link");

        fs::remove_dir(&modules).unwrap();
        fs::write(&modules, "preserve").unwrap();
        let error = tree.preflight_scripts(&arb, strict).unwrap_err();
        assert_eq!(error.code, "ENOTDIR");
        assert_eq!(fs::read_to_string(&modules).unwrap(), "preserve");
        tree.preflight_scripts(&arb, ReifyOptions::default())
            .unwrap();
    }
}
