//! Port of @npmcli/git/lib/lines-to-revs.js.
use indexmap::{IndexMap, IndexSet};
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

// Match the three captured digit runs before invoking semver.valid.
// A suffix separator needs at least one following character. Checking
// only three runs keeps scanning linear even for a long dotted tag.
fn tag_suffix(candidate: &str) -> Option<&str> {
    let mut rest = candidate;
    for field in 0..3 {
        if field != 0 {
            rest = rest.strip_prefix('.')?;
        }
        let tail = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        if tail.len() == rest.len() {
            return None;
        }
        rest = tail;
    }
    Some(rest)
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
        let Some(suffix) = tag_suffix(candidate) else {
            continue;
        };
        if !matches!(suffix.as_bytes(), [] | [b'-' | b'+', _, ..]) {
            continue;
        }
        // An oversized match still consumes the suffix. Do not retry a
        // shorter version embedded in its prerelease or build metadata.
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
    let mut pending = IndexSet::new();
    for doc in lines.lines().filter_map(line_to_rev_doc) {
        // git ls-remote also peels annotated objects under custom refs.
        // Only the refs/tags namespace contributes package versions.
        if let Some(raw) = doc.raw_ref.strip_suffix("^{}") {
            if result.refs.contains_key(raw) {
                peeled.push((raw.to_owned(), doc.sha));
                continue;
            }
            // A filtered listing may have only the peeled record.
            // Preserve both keys in place unless its base arrives later.
            pending.insert(raw.to_owned());
            peeled.push((raw.to_owned(), doc.sha.clone()));
        } else if doc.kind == "tag"
            && let Some(v) = version(&doc.reference)
        {
            // linesToRevsReducer retains the tag document itself.
            // A later short alias can replace its full name in refs.
            tags.insert(v, doc.clone());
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
    pending.retain(|raw| result.refs.contains_key(raw));
    if !pending.is_empty() {
        result.refs.retain(|_, doc| {
            doc.raw_ref
                .strip_suffix("^{}")
                .is_none_or(|raw| !pending.contains(raw))
        });
    }
    // shaList enumerates Object.keys(refs). Short branch and tag names
    // can be array indices, while their refs/ aliases stay in input order.
    let order = |name: &str| {
        if name.starts_with('+') || name.len() > 1 && name.starts_with('0') {
            u32::MAX
        } else {
            name.parse::<u32>().unwrap_or(u32::MAX)
        }
    };
    if !result.refs.keys().map(|name| order(name)).is_sorted() {
        result.refs.sort_by(|a, _, b, _| order(a).cmp(&order(b)));
    }
    for (key, doc) in &result.refs {
        result
            .shas
            .entry(doc.sha.clone())
            .or_default()
            .push(key.clone());
    }
    for (v, mut doc) in tags {
        // Apply a peeled revision only from the same underlying tag.
        // A branch named refs/tags/v1.2.3 is a separate document.
        if let Some(tag) = result.refs.get(&doc.raw_ref)
            && tag.raw_ref == doc.raw_ref
            && tag.sha != doc.sha
        {
            doc.sha.clone_from(&tag.sha);
        }
        if result.refs.get("latest").is_some_and(|r| r.sha == doc.sha) {
            result.dist_tags.insert("latest".into(), v.clone());
        } else if result.refs.get("HEAD").is_some_and(|r| r.sha == doc.sha) {
            result.dist_tags.insert("HEAD".into(), v.clone());
            if !result.refs.contains_key("latest") {
                result.dist_tags.insert("latest".into(), v.clone());
            }
        }
        result.versions.insert(v, doc);
    }
    result
}
