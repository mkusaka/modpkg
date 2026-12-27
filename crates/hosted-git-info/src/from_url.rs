use crate::{
    GitHost,
    hosts::{HOSTS, extract, supports},
    parse_url,
};
use percent_encoding::percent_decode_str;

fn decode(input: &str) -> Option<String> {
    for (i, _) in input.match_indices('%') {
        if !input
            .as_bytes()
            .get(i + 1..i + 3)?
            .iter()
            .all(u8::is_ascii_hexdigit)
        {
            return None;
        }
    }
    percent_decode_str(input)
        .decode_utf8()
        .ok()
        .map(|s| s.into_owned())
}

fn is_github_shorthand(base: &str) -> bool {
    !base.starts_with(['.', '/'])
        && !base.ends_with('/')
        && !base.contains(['@', ':'])
        && !base.contains(char::is_whitespace)
        && base.matches('/').count() == 1
}

pub fn from_url(input: &str) -> Option<GitHost> {
    let (base, fragment) = input.split_once('#').unwrap_or((input, ""));
    let shortcut = if is_github_shorthand(base) {
        Some(("github", base))
    } else {
        base.split_once(':')
    };
    if let Some((prefix, path)) = shortcut
        && let Some(&(provider, domain)) = HOSTS.iter().find(|(key, _)| *key == prefix)
    {
        return shortcut_host(path, fragment, provider, domain);
    }
    let url = parse_url(input)?;
    let hostname = url.host_str()?;
    let hostname = hostname.strip_prefix("www.").unwrap_or(hostname);
    let &(provider, domain) = HOSTS.iter().find(|(_, domain)| *domain == hostname)?;
    if !supports(provider, url.scheme()) {
        return None;
    }
    let representation = match url.scheme() {
        "git+ssh" | "ssh" => "sshurl",
        "git" => "git",
        "http" => "http",
        _ => "https",
    };
    let auth =
        if representation == "sshurl" || url.username().is_empty() && url.password().is_none() {
            None
        } else if let Some(password) = url.password() {
            Some(format!("{}:{password}", url.username()))
        } else {
            Some(url.username().to_owned())
        };
    let (user, project, reference) = extract(
        provider,
        url.path().strip_prefix('/')?,
        url.fragment().unwrap_or_default(),
    )?;
    let project = project.strip_suffix(".git").unwrap_or(project);
    if user == Some("") || project.is_empty() {
        return None;
    }
    Some(GitHost {
        provider,
        domain,
        representation,
        auth,
        user: match user {
            Some(u) => Some(decode(u)?),
            None => None,
        },
        project: decode(project)?,
        committish: Some(decode(reference)?).filter(|s| !s.is_empty()),
    })
}

/// An application-local extension registry. Adding a custom host must not
/// change the hosts trusted by unrelated callers in the same process.
#[derive(Default)]
pub struct HostRegistry {
    hosts: Vec<Host>,
}

pub struct Host {
    pub provider: &'static str,
    pub domain: &'static str,
    pub protocols: &'static [&'static str],
    pub extract: fn(&url::Url) -> Option<Coordinates>,
}

pub struct Coordinates {
    pub user: Option<String>,
    pub project: String,
    pub committish: Option<String>,
}

impl HostRegistry {
    pub fn add_host(&mut self, host: Host) {
        self.hosts.push(host);
    }

    pub fn from_url(&self, input: &str) -> Option<GitHost> {
        let (base, fragment) = input.split_once('#').unwrap_or((input, ""));
        if let Some((prefix, path)) = base.split_once(':')
            && let Some(host) = self.hosts.iter().rev().find(|h| prefix == h.provider)
        {
            return shortcut_host(path, fragment, host.provider, host.domain);
        }
        if !base.contains(':') {
            return from_url(input);
        }
        let url = parse_url(input)?;
        let hostname = url.host_str().unwrap_or("");
        let Some(host) = self.hosts.iter().rev().find(|h| h.domain == hostname) else {
            return from_url(input);
        };
        if !host.protocols.contains(&url.scheme()) {
            return None;
        }
        let fields = (host.extract)(&url)?;
        let representation = match url.scheme() {
            "git" => "git",
            "ssh" | "git+ssh" => "sshurl",
            "https" | "git+https" => "https",
            "http" => "http",
            _ => return None,
        };
        Some(GitHost {
            provider: host.provider,
            domain: host.domain,
            user: fields.user,
            project: fields.project,
            committish: fields.committish,
            representation,
            auth: None,
        })
    }
}

fn shortcut_host(
    path: &str,
    fragment: &str,
    provider: &'static str,
    domain: &'static str,
) -> Option<GitHost> {
    let path = path.strip_prefix('/').unwrap_or(path);
    let path = path.split_once('@').map_or(path, |(_, s)| s);
    let (user, project) = match path.rsplit_once('/') {
        Some((u, p)) => (Some(decode(u)?).filter(|s| !s.is_empty()), p),
        None => (None, path),
    };
    let project = decode(project)?;
    Some(GitHost {
        provider,
        domain,
        user,
        project: project.strip_suffix(".git").unwrap_or(&project).into(),
        committish: Some(decode(fragment)?).filter(|s| !s.is_empty()),
        auth: None,
        representation: "shortcut",
    })
}
