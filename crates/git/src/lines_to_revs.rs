//! Port of @npmcli/git/lib/lines-to-revs.js.
use indexmap::IndexMap;
use modpkg_node_semver::{Options, SemVer};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevDoc {
    pub sha: String,
    pub reference: String,
    pub raw_ref: String,
    pub kind: &'static str,
}
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Revs {
    pub versions: IndexMap<String, RevDoc>,
    pub dist_tags: IndexMap<String, String>,
    pub refs: IndexMap<String, RevDoc>,
    pub shas: IndexMap<String, Vec<String>>,
}
pub fn valid_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn line_to_rev_doc(line: &str) -> Option<RevDoc> {
    let mut parts = line.split_ascii_whitespace();
    let sha = parts.next()?;
    let raw = parts.next()?;
    if !valid_sha(sha) {
        return None;
    }
    let (reference, kind) = if let Some(tag) = raw.strip_prefix("refs/tags/") {
        (tag, "tag")
    } else if let Some(branch) = raw.strip_prefix("refs/heads/") {
        (branch, "branch")
    } else if raw.starts_with("refs/pull/") {
        let pr = &raw["refs/".len()..];
        (pr.strip_suffix("/head").unwrap_or(pr), "pull")
    } else if raw == "HEAD" {
        ("HEAD", "head")
    } else {
        (raw, "other")
    };
    Some(RevDoc {
        sha: sha.into(),
        reference: reference.into(),
        raw_ref: raw.into(),
        kind,
    })
}

// Extract the numeric suffix from tags such as release-v1.2.3.
fn version(tag: &str) -> Option<String> {
    let mut digit = false;
    for (i, b) in tag.bytes().enumerate() {
        let start = !digit && b.is_ascii_digit();
        digit = b.is_ascii_digit();
        if !start {
            continue;
        }
        let candidate = &tag[i..];
        if candidate.len() > 256 {
            continue;
        }
        let core = candidate.split(['-', '+']).next()?;
        let mut parts = core.split('.');
        if !(0..3).all(|_| {
            parts
                .next()
                .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        }) || parts.next().is_some()
        {
            continue;
        }
        return SemVer::parse_with(
            candidate,
            Options {
                loose: true,
                ..Default::default()
            },
        )
        .ok()
        .map(|v| v.to_string());
    }
    None
}
pub fn lines_to_revs(lines: &str) -> Revs {
    let mut result = Revs::default();
    let mut tags = IndexMap::new();
    let mut peeled = Vec::new();
    for doc in lines.lines().filter_map(line_to_rev_doc) {
        if doc.kind == "tag" {
            if let Some(raw) = doc.raw_ref.strip_suffix("^{}") {
                peeled.push((raw.to_owned(), doc.sha));
                continue;
            }
            if let Some(v) = version(&doc.reference) {
                tags.insert(v, doc.raw_ref.clone());
            }
        }
        result.refs.insert(doc.reference.clone(), doc.clone());
        result.refs.insert(doc.raw_ref.clone(), doc);
    }
    for (raw, sha) in peeled {
        if let Some(doc) = result.refs.get_mut(&raw) {
            doc.sha = sha.clone();
            let name = doc.reference.clone();
            if let Some(alias) = result.refs.get_mut(&name)
                && alias.raw_ref == raw
            {
                alias.sha = sha;
            }
        }
    }
    for (key, doc) in &result.refs {
        result
            .shas
            .entry(doc.sha.clone())
            .or_default()
            .push(key.clone());
    }
    for (v, raw) in tags {
        let doc = &result.refs[&raw];
        if result.refs.get("latest").is_some_and(|r| r.sha == doc.sha) {
            result.dist_tags.insert("latest".into(), v.clone());
        } else if result.refs.get("HEAD").is_some_and(|r| r.sha == doc.sha) {
            result.dist_tags.insert("HEAD".into(), v.clone());
            if !result.refs.contains_key("latest") {
                result.dist_tags.insert("latest".into(), v.clone());
            }
        }
        result.versions.insert(v, doc.clone());
    }
    result
}
