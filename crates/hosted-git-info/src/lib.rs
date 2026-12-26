//! Port of the URL and clone representation logic in npm/hosted-git-info.
mod from_url;
mod hosts;
mod parse_url;

pub use from_url::from_url;
pub use parse_url::parse_url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHost {
    pub provider: &'static str,
    pub domain: &'static str,
    pub user: Option<String>,
    pub project: String,
    pub committish: Option<String>,
    pub auth: Option<String>,
    pub representation: &'static str,
}

impl GitHost {
    fn path(&self) -> String {
        if self.provider == "gist" {
            return self.project.clone();
        }
        format!(
            "{}/{}",
            self.user.as_deref().unwrap_or("null"),
            self.project
        )
    }

    pub fn render(&self, representation: &str, no_git_plus: bool, no_committish: bool) -> String {
        let path = self.path();
        let domain = self.domain;
        let auth = self
            .auth
            .as_ref()
            .filter(|_| self.provider != "gist")
            .map_or_else(String::new, |a| format!("{a}@"));
        let hash = self
            .committish
            .as_ref()
            .filter(|_| !no_committish)
            .map_or_else(String::new, |c| format!("#{c}"));
        let prefix = if no_git_plus { "" } else { "git+" };
        match representation {
            "shortcut" => format!("{}:{path}{hash}", self.provider),
            "ssh" => format!("git@{domain}:{path}.git{hash}"),
            "https" if self.provider == "sourcehut" => format!("https://{domain}/{path}{hash}"),
            "https" => format!("{prefix}https://{auth}{domain}/{path}.git{hash}"),
            "git" => format!("git://{auth}{domain}/{path}.git{hash}"),
            _ => format!("{prefix}ssh://git@{domain}/{path}.git{hash}"),
        }
    }

    pub fn fetch_spec(&self) -> Option<String> {
        (self.representation != "shortcut").then(|| self.render(self.representation, true, true))
    }
}

impl std::fmt::Display for GitHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.render(self.representation, false, false))
    }
}
