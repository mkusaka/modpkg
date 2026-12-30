//! Registry selection and request parameters from npm-registry-fetch/lib/index.js.
use super::{Config, Url, checked_http_url, endpoint};
use modpkg_config::Source;
use std::collections::HashMap;
use std::io::{self, Error, ErrorKind};

/// Prefer the package's own registry, then the configured default scope.
pub fn pick_registry<'a>(spec: &str, config: &'a Config) -> &'a str {
    let scoped = spec
        .strip_prefix('@')
        .and_then(|s| s.split_once('/'))
        .and_then(|(scope, _)| config.get(&format!("@{scope}:registry")))
        .filter(|s| !s.is_empty());
    scoped.unwrap_or_else(|| config.registry_for(""))
}

fn query_index(key: &str) -> u32 {
    if key.starts_with('+') || (key.len() > 1 && key.starts_with('0')) {
        return u32::MAX;
    }
    key.parse().unwrap_or(u32::MAX)
}

/// String-valued opts.query goes through node:querystring.parse first.
/// Its default limit counts empty pairs. Repeated fields become arrays
/// which URLSearchParams.set converts to comma-separated strings.
pub fn request_url_with_query_string(
    uri: &str,
    spec: Option<&str>,
    config: &Config,
    query: &str,
) -> Result<Url, String> {
    use std::borrow::Cow;

    // A single field cannot repeat. Bypass the position table and let
    // request_url handle replacement if the URI already has a query.
    if !query.contains('&') {
        let Some((key, value)) = url::form_urlencoded::parse(query.as_bytes()).next() else {
            return request_url(uri, spec, config, &[]);
        };
        return request_url(uri, spec, config, &[(&key, Some(&value))]);
    }

    // Plain query fields can borrow the caller's input until URL encoding.
    // Only repeated values need a mutable comma-separated buffer.
    let mut params = Vec::<(Cow<'_, str>, Cow<'_, str>)>::new();
    let mut positions = HashMap::new();
    for pair in query.split('&').take(1000) {
        let Some((key, value)) = url::form_urlencoded::parse(pair.as_bytes()).next() else {
            continue;
        };
        let index = *positions.entry(key.clone()).or_insert(params.len());
        if let Some((_, previous)) = params.get_mut(index) {
            let previous = previous.to_mut();
            previous.push(',');
            previous.push_str(&value);
        } else {
            params.push((key, value));
        }
    }
    // Parsed keys are already unique. Without existing URI parameters
    // there is no need for a second key map or a temporary fields vector.
    if !uri.contains('?') {
        let mut url = request_url(uri, spec, config, &[])?;
        if !params.is_empty() {
            if !params.is_sorted_by_key(|(key, _)| query_index(key)) {
                params.sort_by_key(|(key, _)| query_index(key));
            }
            url.query_pairs_mut().extend_pairs(params);
        }
        return Ok(url);
    }
    let fields: Vec<_> = params
        .iter()
        .map(|(k, v)| (k.as_ref(), Some(v.as_ref())))
        .collect();
    request_url(uri, spec, config, &fields)
}

/// Relative request paths are resolved under the registry directory. An
/// absolute URL retains its own origin, including for credential lookup.
pub fn request_url(
    uri: &str,
    spec: Option<&str>,
    config: &Config,
    query: &[(&str, Option<&str>)],
) -> Result<Url, String> {
    let uri = uri.trim();
    if uri.contains(['#', '\\']) || uri.chars().any(char::is_control) {
        return Err("Invalid registry URL".into());
    }
    let mut url = if let Ok(parsed) = Url::parse(uri) {
        // The raw spelling was checked above. Reuse the parsed absolute
        // URL for both scheme/authority validation and query updates.
        checked_http_url(parsed).map_err(|e| e.to_string())?
    } else {
        let registry = spec
            .map(|s| pick_registry(s, config))
            .or_else(|| config.get("registry"))
            .unwrap_or("https://registry.npmjs.org/");
        let (path, existing) = uri
            .split_once('?')
            .map_or((uri, None), |(p, q)| (p, Some(q)));
        let mut url = endpoint(registry.trim(), path.strip_prefix('/').unwrap_or(path))?;
        url.set_query(existing);
        url
    };
    if let [(key, Some(value))] = query
        && url.query().is_none()
    {
        url.query_pairs_mut().append_pair(key, value);
        return Ok(url);
    }
    if query.iter().any(|(_, v)| v.is_some()) {
        let mut pairs: Vec<_> = url.query_pairs().into_owned().collect();
        // Object.keys visits array indices first. Preserve the original
        // position of existing URL parameters when replacing their values.
        let mut fields = std::borrow::Cow::Borrowed(query);
        if !query.is_sorted_by_key(|(key, _)| query_index(key)) {
            fields.to_mut().sort_by_key(|(key, _)| query_index(key));
        }
        // URLSearchParams.set replaces the first existing occurrence and
        // drops later ones. Scan the URL once, even for a large query.
        let mut updates = HashMap::new();
        for &(key, value) in fields.iter() {
            if value.is_some() {
                updates.insert(key, value);
            }
        }
        pairs.retain_mut(|(key, value)| {
            let Some(update) = updates.get_mut(key.as_str()) else {
                return true;
            };
            let Some(next) = update.take() else {
                return false;
            };
            next.clone_into(value);
            true
        });
        let mut output = url.query_pairs_mut();
        output.clear().extend_pairs(pairs);
        // New keys follow the retained URL parameters. Serialize the
        // borrowed values directly, including empty strings.
        for &(key, value) in fields.iter() {
            if value.is_some()
                && let Some(Some(next)) = updates.remove(key)
            {
                output.append_pair(key, next);
            }
        }
    }
    Ok(url)
}

/// Request metadata may contain project or session information. Only send
/// explicitly configured values to the selected registry, never a CDN.
pub(super) fn headers<'a>(
    url: &Url,
    c: &'a Config,
) -> impl Iterator<Item = (&'static str, &'a str)> {
    let registry = c.get("registry").and_then(|r| endpoint(r, "").ok());
    let matches = registry
        .is_some_and(|base| url.origin() == base.origin() && url.path().starts_with(base.path()));
    [
        ("user-agent", "user-agent"),
        ("npm-session", "npm-session"),
        ("scope", "npm-scope"),
        ("npm-command", "npm-command"),
        ("auth-type", "npm-auth-type"),
    ]
    .into_iter()
    .filter_map(move |(key, name)| {
        if !matches || c.interpolated(key) || c.source(key) == Some(Source::Project) {
            return None;
        }
        let rendered = (key == "user-agent")
            .then(|| c.registry_user_agent())
            .flatten();
        rendered
            .or_else(|| match c.source(key) {
                None | Some(Source::Default) => None,
                _ => c.get(key),
            })
            .filter(|s| !s.is_empty() && !s.contains("${") && !s.chars().any(char::is_control))
            .map(|v| (name, v))
    })
}

/// Verify before releasing any response bytes to the caller.
pub fn get_verified(
    raw: &str,
    c: &Config,
    integrity: &modpkg_ssri::Integrity,
) -> io::Result<Vec<u8>> {
    let bytes = super::get_with_config(raw, c)?;
    integrity.check_data(&bytes).map_err(|_| {
        Error::new(
            ErrorKind::InvalidData,
            "EINTEGRITY: registry response integrity mismatch",
        )
    })?;
    Ok(bytes)
}
