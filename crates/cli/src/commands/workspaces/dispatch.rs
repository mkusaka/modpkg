//! Native equivalent of npm.execCommandClass for commands with definitions.
use super::Selection;
use crate::base_cmd::flags::{Definition, Parsed, parse};
use std::path::PathBuf;

type Targets = Vec<(Option<String>, PathBuf)>;

impl Selection {
    /// Parse per-command flags once, after consuming workspace selectors.
    /// Keep selected names and paths together for workspace-aware handlers.
    pub(in crate::commands) fn dispatch<T>(
        self,
        definitions: &[Definition],
        exec: impl FnOnce(PathBuf, Parsed) -> Result<T, String>,
        exec_workspaces: impl FnOnce(PathBuf, Targets, Parsed) -> Result<T, String>,
    ) -> Result<T, String> {
        let parsed = parse(definitions, &self.args)?;
        if let Some(prefix) = self.workspace_prefix {
            exec_workspaces(prefix, self.targets, parsed)
        } else {
            let (_, root) = self.targets.into_iter().next().ok_or("No project root")?;
            exec(root, parsed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::workspaces::select_at;
    use std::fs;

    fn definitions(default: &'static str) -> [Definition; 1] {
        [Definition {
            key: "testflag",
            default: Some(default),
            ..Default::default()
        }]
    }

    #[test]
    fn definitions_without_workspaces() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"test-pkg","version":"1.0.0"}"#,
        )
        .unwrap();
        let args = ["arg1", "arg2"].map(String::from);
        let selection = select_at(&args, false, root.into(), root).unwrap();
        let parsed = selection
            .dispatch(
                &definitions("default-value"),
                |path, flags| {
                    assert_eq!(path, root);
                    Ok(flags)
                },
                |_, _, _| panic!("unexpected workspace dispatch"),
            )
            .unwrap();
        assert_eq!(parsed.rest, ["arg1", "arg2"]);
        assert_eq!(parsed.values["testflag"].as_deref(), Some("default-value"));
    }

    #[test]
    fn definitions_with_workspaces() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let member = root.join("packages/a");
        fs::create_dir_all(&member).unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"name":"root","version":"1.0.0","workspaces":["./packages/a"]}"#,
        )
        .unwrap();
        fs::write(
            member.join("package.json"),
            r#"{"name":"workspace-a","version":"1.0.0"}"#,
        )
        .unwrap();
        let args = ["--workspace", "./packages/a", "wsarg1"].map(String::from);
        let selection = select_at(&args, false, root.into(), root).unwrap();
        let parsed = selection
            .dispatch(
                &definitions("ws-default"),
                |_, _| panic!("expected workspace dispatch"),
                |prefix, targets, flags| {
                    assert_eq!(prefix, root);
                    assert_eq!(targets, [(Some("workspace-a".to_owned()), member)]);
                    Ok(flags)
                },
            )
            .unwrap();
        assert_eq!(parsed.rest, ["wsarg1"]);
        assert_eq!(parsed.values["testflag"].as_deref(), Some("ws-default"));
    }
}
