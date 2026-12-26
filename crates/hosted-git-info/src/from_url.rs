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
        let path = path.strip_prefix('/').unwrap_or(path);
        let path = path.split_once('@').map_or(path, |(_, s)| s);
        let (user, project) = match path.rsplit_once('/') {
            Some((u, p)) => (Some(decode(u)?).filter(|s| !s.is_empty()), p),
            None => (None, path),
        };
        let project = decode(project)?;
        return Some(GitHost {
            provider,
            domain,
            user,
            project: project.strip_suffix(".git").unwrap_or(&project).into(),
            committish: Some(decode(fragment)?).filter(|s| !s.is_empty()),
            auth: None,
            representation: "shortcut",
        });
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
