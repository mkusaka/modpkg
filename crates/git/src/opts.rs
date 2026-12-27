//! @npmcli/git/lib/opts.js for callers preparing their own git commands.
//! The isolated package fetcher supplies its own explicit environment.
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

pub type Environment = BTreeMap<OsString, OsString>;

/// Cache only the two presence checks. Config values are left for Git to
/// interpret and never copied into the environment.
#[derive(Default)]
pub struct GitConfig {
    ask_pass: bool,
    ssh_command: bool,
}

impl GitConfig {
    pub fn load(home: &Path) -> Self {
        Self::read(|| std::fs::read_to_string(home.join(".gitconfig")))
    }

    fn read(read_file: impl FnOnce() -> std::io::Result<String>) -> Self {
        let mut config = Self::default();
        let mut core = false;
        for line in read_file().unwrap_or_default().lines().map(str::trim) {
            if line.starts_with('[') {
                core = line.eq_ignore_ascii_case("[core]");
            } else if core {
                let key = line.split_once('=').map_or(line, |(key, _)| key.trim());
                config.ask_pass |= key.eq_ignore_ascii_case("askpass");
                config.ssh_command |= key.eq_ignore_ascii_case("sshcommand");
            }
        }
        config
    }

    /// Explicit environments replace all inherited values. Always spawn
    /// directly, without a shell or changes to process identity.
    pub fn command(
        &self,
        executable: &Path,
        inherited: Environment,
        explicit: Option<Environment>,
    ) -> Command {
        let mut command = Command::new(executable);
        command.env_clear();
        if let Some(env) = explicit {
            command.envs(env);
        } else {
            if !self.ask_pass {
                command.env("GIT_ASKPASS", "echo");
            }
            if !self.ssh_command {
                command.env("GIT_SSH_COMMAND", "ssh -oStrictHostKeyChecking=accept-new");
            }
            command.envs(inherited);
        }
        command
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::ErrorKind;

    fn env(
        config: &GitConfig,
        inherited: Environment,
        explicit: Option<Environment>,
    ) -> Environment {
        let cmd = config.command(Path::new("git"), inherited, explicit);
        assert_eq!(cmd.get_program(), "git");
        assert_eq!(cmd.get_args().count(), 0);
        cmd.get_envs()
            .map(|(key, value)| (key.to_owned(), value.unwrap().to_owned()))
            .collect()
    }

    fn defaults(config: GitConfig) {
        let actual = env(&config, Environment::new(), None);
        assert_eq!(actual.len(), 2);
        assert_eq!(actual[std::ffi::OsStr::new("GIT_ASKPASS")], "echo");
        assert_eq!(
            actual[std::ffi::OsStr::new("GIT_SSH_COMMAND")],
            "ssh -oStrictHostKeyChecking=accept-new"
        );
    }

    #[test]
    fn default_options() {
        defaults(GitConfig::default());
    }

    #[test]
    fn read_failure() {
        defaults(GitConfig::read(|| Err(ErrorKind::PermissionDenied.into())));
    }

    #[test]
    fn missing_file() {
        let dir = tempfile::tempdir().unwrap();
        defaults(GitConfig::load(dir.path()));
    }

    #[test]
    fn existing_env() {
        let original = Environment::from([
            ("GIT_ASKPASS".into(), "test_askpass".into()),
            ("GIT_SSH_COMMAND".into(), "test_ssh_command".into()),
        ]);
        assert_eq!(env(&GitConfig::default(), original.clone(), None), original);
    }

    #[test]
    fn explicit_environment() {
        let custom = Environment::from([("override".into(), "for some reason".into())]);
        let inherited = Environment::from([("unused".into(), "value".into())]);
        let actual = env(&GitConfig::default(), inherited, Some(custom.clone()));
        assert_eq!(actual, custom);
    }

    const CORE: &str = "[core]\n askpass = echo\n sshCommand = custom_ssh_command\n";

    #[test]
    fn config_precedence() {
        let config = GitConfig::read(|| Ok(CORE.into()));
        assert!(env(&config, Environment::new(), None).is_empty());
    }

    #[test]
    fn cached_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".gitconfig");
        std::fs::write(&path, CORE).unwrap();
        let config = GitConfig::load(dir.path());
        std::fs::remove_file(path).unwrap();
        assert!(config.ask_pass && config.ssh_command);
        assert!(env(&config, Environment::new(), None).is_empty());
        defaults(GitConfig::load(dir.path()));
    }
}
