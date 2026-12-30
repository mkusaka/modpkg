//! Workspace discovery from @npmcli/config/lib/index.js loadLocalPrefix.
use crate::{Config, Env, Environment, Source};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub(super) struct Discovery<'a> {
    exclude: Option<&'a Path>,
}

fn manifest(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|metadata| metadata.is_file())
}

impl Config {
    /// Commands which have already selected a workspace root can report
    /// the skipped member config without re-reading or parsing it.
    pub fn ignored_workspace_config(member: &Path) -> Option<String> {
        let npmrc = member.join(".npmrc");
        manifest(&npmrc).then(|| format!("ignoring workspace config at {}", npmrc.display()))
    }

    /// Discover the project npmrc without rebasing CLI paths or changing cwd.
    pub fn discover_with_cli(cwd: &Path, cli: &Env) -> io::Result<Self> {
        let (env, order) = super::loader::process_env();
        let input = Environment {
            raw: &env,
            order: &order,
        };
        Self::load_inner(cwd, input, cli, None, Some(Discovery { exclude: None }))
    }

    /// Use this when starting with an invocation directory. When the caller
    /// already has the project root, load_from avoids walking its ancestors.
    pub fn discover_from(
        cwd: &Path,
        env: &Env,
        cli: &Env,
        builtin: Option<&Path>,
        exclude_npm_cwd: Option<&Path>,
    ) -> io::Result<Self> {
        Self::load_inner(
            cwd,
            env.into(),
            cli,
            builtin,
            Some(Discovery {
                exclude: exclude_npm_cwd,
            }),
        )
    }

    pub fn discovery_messages(&self) -> &[String] {
        &self.discovery_messages
    }

    /// Return the first ancestor declaring the given package as a workspace.
    /// A malformed ancestor manifest cannot claim ownership of the package.
    pub fn workspace_parent(
        package: &Path,
        exclude: Option<&Path>,
    ) -> io::Result<Option<(String, PathBuf)>> {
        if !manifest(&package.join("package.json")) || exclude == Some(package) {
            return Ok(None);
        }
        for parent in package
            .ancestors()
            .skip(1)
            .take_while(|&p| exclude != Some(p))
        {
            let file = parent.join("package.json");
            if !manifest(&file) {
                continue;
            }
            let Some(pkg) = fs::read(&file)
                .ok()
                .and_then(|bytes| modpkg_map_workspaces::workspace_manifest(&file, &bytes).ok())
            else {
                continue;
            };
            let workspaces = &pkg["workspaces"];
            if workspaces.is_null()
                || workspaces == false
                || workspaces == ""
                || workspaces.as_f64() == Some(0.0)
            {
                continue;
            }
            let members =
                modpkg_map_workspaces::map_workspaces(&pkg, parent, &[]).map_err(|e| {
                    io::Error::new(io::ErrorKind::InvalidData, format!("{}: {e}", e.code))
                })?;
            if let Some((name, _)) = members.into_iter().find(|(_, path)| path == package) {
                return Ok(Some((name, parent.to_path_buf())));
            }
        }
        Ok(None)
    }

    pub(super) fn discover_prefix(
        &mut self,
        cwd: &Path,
        options: Discovery<'_>,
    ) -> io::Result<PathBuf> {
        if self.source("prefix") == Some(Source::Cli)
            && let Some(explicit) = self.get("prefix")
        {
            return Ok(explicit.into());
        }
        let Some(local) = cwd
            .ancestors()
            .take_while(|&p| options.exclude != Some(p))
            .find(|p| manifest(&p.join("package.json")) || p.join("node_modules").is_dir())
        else {
            return Ok(cwd.to_path_buf());
        };
        if self.get("global") == Some("true")
            || self.get("location") == Some("global")
            || self.source("workspaces") == Some(Source::Cli)
                && self.get("workspaces") == Some("false")
        {
            return Ok(local.to_path_buf());
        }
        let Some((_, root)) = Self::workspace_parent(local, options.exclude)? else {
            return Ok(local.to_path_buf());
        };
        if let Some(message) = Self::ignored_workspace_config(local) {
            self.discovery_messages.push(message);
        }
        self.layers
            .entry(Source::Default)
            .or_default()
            .insert("workspace".into(), vec![local.display().to_string()]);
        self.discovery_messages
            .push(format!("found workspace root at {}", root.display()));
        Ok(root)
    }
}

// npm/cli 7acc3775 workspaces/config/lib/index.js loadLocalPrefix continues
// past unreadable or falsy workspace declarations to the next ancestor.
#[test]
fn invalid_ancestors_do_not_hide_a_valid_outer_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("nested/a");
    fs::create_dir_all(&member).unwrap();
    fs::write(member.join("package.json"), r#"{"name":"a"}"#).unwrap();
    let outer = r#"{"workspaces":["nested/a"]}"#;
    fs::write(root.join("package.json"), outer).unwrap();
    for body in [
        r#"{"workspaces":["a"],"bin":[1]}"#,
        r#"{"workspaces":false}"#,
        r#"{"workspaces":0}"#,
        r#"{"workspaces":""}"#,
    ] {
        fs::write(root.join("nested/package.json"), body).unwrap();
        let owner = Config::workspace_parent(&member, None).unwrap();
        assert_eq!(owner, Some(("a".into(), root.to_path_buf())), "{body}");
    }
}
