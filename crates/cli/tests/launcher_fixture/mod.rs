use std::{fs, path::Path};

pub fn install_helpers(root: &Path) {
    for (name, source) in [
        (
            "launch.cjs",
            include_str!("../../../../npm/cli/bin/launch.cjs"),
        ),
        (
            "validate-engines.cjs",
            include_str!("../../../../npm/cli/bin/validate-engines.cjs"),
        ),
    ] {
        fs::write(root.join("bin").join(name), source).unwrap();
    }
}
