//! Text-level ssri parse/stringify. This representation preserves options
//! and incomplete digests for inspection. It is never accepted by cache or
//! lockfile verification; use Integrity::parse on the original input there.
const SPEC: [&str; 3] = ["sha512", "sha384", "sha256"];
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry<'a> {
    pub source: &'a str,
    pub algorithm: &'a str,
    pub digest: &'a str,
    pub options: Vec<&'a str>,
}
fn base64_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/')
}
impl<'a> Entry<'a> {
    pub fn parse(source: &'a str, strict: bool) -> Self {
        let source = source.trim();
        let invalid = Self {
            source,
            ..Default::default()
        };
        let Some((algorithm, tail)) = source.split_once('-') else {
            return invalid;
        };
        let mut parts = tail.split('?');
        let digest = parts.next().unwrap();
        if digest.is_empty()
            || source.chars().any(char::is_whitespace)
            || !(SPEC.contains(&algorithm)
                || !strict
                    && matches!(
                        algorithm,
                        "md5"
                            | "sha1"
                            | "sha224"
                            | "ripemd160"
                            | "rmd160"
                            | "sm3"
                            | "blake2b512"
                            | "blake2s256"
                            | "shake128"
                            | "shake256"
                    ))
        {
            return invalid;
        }
        let options: Vec<_> = parts.collect();
        if strict
            && (!(44..=88).contains(&digest.len())
                || !digest.bytes().all(|b| base64_byte(b) || b == b'=')
                || !options
                    .iter()
                    .all(|s| s.bytes().all(|b| b.is_ascii_graphic())))
        {
            return invalid;
        }
        Self {
            source,
            algorithm,
            digest,
            options,
        }
    }
    pub fn stringify(&self, strict: bool) -> String {
        let body = self.digest.trim_end_matches('=');
        if self.algorithm.is_empty()
            || self.digest.is_empty()
            || strict
                && (!SPEC.contains(&self.algorithm)
                    || body.is_empty()
                    || self.digest.len() - body.len() > 2
                    || !body.bytes().all(base64_byte)
                    || !self
                        .options
                        .iter()
                        .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic())))
        {
            return String::new();
        }
        let mut text = format!("{}-{}", self.algorithm, self.digest);
        for opt in &self.options {
            text.push('?');
            text.push_str(opt);
        }
        text
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Metadata<'a>(Vec<Entry<'a>>);
impl<'a> Metadata<'a> {
    pub fn parse(sri: &'a str, strict: bool) -> Option<Self> {
        Self::from_entries(sri.split_whitespace().map(|s| Entry::parse(s, strict)))
    }
    pub fn from_entries(entries: impl IntoIterator<Item = Entry<'a>>) -> Option<Self> {
        let entries: Vec<_> = entries
            .into_iter()
            .filter(|e| !e.algorithm.is_empty() && !e.digest.is_empty())
            .collect();
        (!entries.is_empty()).then_some(Self(entries))
    }
    pub fn hashes<'b>(&'b self, algorithm: &'b str) -> impl Iterator<Item = &'b Entry<'a>> {
        self.0.iter().filter(move |e| e.algorithm == algorithm)
    }
    pub fn stringify(&self, strict: bool, sep: &str) -> String {
        let mut separator = String::new();
        let mut replacing = false;
        for ch in sep.chars() {
            if strict && !ch.is_whitespace() {
                if !replacing {
                    separator.push(' ');
                }
                replacing = true;
            } else {
                separator.push(ch);
                replacing = false;
            }
        }
        if separator.is_empty() {
            separator.push(' ');
        }
        let mut groups = Vec::new();
        if strict {
            groups.extend(SPEC);
        } else {
            for e in &self.0 {
                if !groups.contains(&e.algorithm) {
                    groups.push(e.algorithm);
                }
            }
        }
        groups
            .into_iter()
            .flat_map(|a| self.hashes(a))
            .map(|e| e.stringify(strict))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(&separator)
    }
}
