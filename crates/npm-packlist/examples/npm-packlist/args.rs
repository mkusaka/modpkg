use modpkg_arborist::Arborist;
use modpkg_npm_packlist::packlist;
use std::{io, path::Path};

pub fn run(cwd: &Path, args: &[&str]) -> io::Result<String> {
    let mut dirs = Vec::new();
    let mut sort = false;
    for &arg in args {
        match arg {
            "-h" | "--help" => {
                return Ok("usage: npm-packlist [-s --sort] [directory, directory, ...]\n".into());
            }
            "-s" | "--sort" => sort = true,
            dir => dirs.push(dir),
        }
    }
    let group = !dirs.is_empty();
    if !group {
        dirs.push(".");
    }
    let mut output = String::new();
    for dir in dirs {
        let root = cwd.join(dir).canonicalize()?;
        let tree = Arborist::new(&root)
            .load_actual()
            .map_err(|e| io::Error::other(e.to_string()))?;
        let pkg = &tree
            .inventory
            .get("")
            .ok_or_else(|| io::Error::other("missing project root"))?
            .package;
        let mut paths = packlist(&root, pkg)?;
        if sort {
            let collator = icu_collator::Collator::try_new(
                icu_locale_core::locale!("en").into(),
                Default::default(),
            )
            .expect("compiled English collation data");
            paths.sort_by(|a, b| collator.compare(a, b));
        }
        if group {
            output.push_str(&format!("> {dir}\n  "));
        }
        output.push_str(&paths.join(if group { "\n  " } else { "\n" }));
        output.push('\n');
    }
    Ok(output)
}
