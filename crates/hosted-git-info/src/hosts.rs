pub const HOSTS: [(&str, &str); 5] = [
    ("github", "github.com"),
    ("gitlab", "gitlab.com"),
    ("bitbucket", "bitbucket.org"),
    ("gist", "gist.github.com"),
    ("sourcehut", "git.sr.ht"),
];

pub fn supports(host: &str, scheme: &str) -> bool {
    match scheme {
        "git+ssh" | "https" => true,
        "git+https" | "ssh" => host != "sourcehut",
        "git" => matches!(host, "github" | "gist"),
        "http" => host == "github",
        _ => false,
    }
}

pub fn extract<'a>(
    host: &str,
    path: &'a str,
    fragment: &'a str,
) -> Option<(Option<&'a str>, &'a str, &'a str)> {
    let mut iter = path.split('/');
    let user = iter.next()?;
    let project = iter.next().unwrap_or_default();
    let aux = iter.next().unwrap_or_default();
    match host {
        "gitlab" => {
            if path.contains("/-/") || path.contains("/archive.tar.gz") {
                return None;
            }
            let (user, project) = path.rsplit_once('/')?;
            Some((Some(user), project, fragment))
        }
        "github" if aux == "tree" => Some((Some(user), project, iter.next().unwrap_or_default())),
        "github" if !aux.is_empty() => None,
        "gist" if aux == "raw" => None,
        "gist" if project.is_empty() => Some((None, user, fragment)),
        "bitbucket" if aux == "get" => None,
        "sourcehut" if aux == "archive" => None,
        _ => Some((Some(user), project, fragment)),
    }
}
