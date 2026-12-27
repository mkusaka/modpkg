//! Text-level ssri parse/stringify. This representation preserves options
//! and incomplete digests for inspection. It is never accepted by cache or
//! lockfile verification; use Integrity::parse on the original input there.
use crate::{Hash, Integrity, StreamResult, invalid};
use base64::{
    Engine, alphabet,
    engine::{
        DecodePaddingMode,
        general_purpose::{GeneralPurpose, GeneralPurposeConfig, STANDARD},
    },
};
use serde::{Serialize, Serializer};
use std::borrow::Cow;
use std::io::{Read, Result};

const SPEC: [&str; 3] = ["sha512", "sha384", "sha256"];
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry<'a> {
    pub source: Cow<'a, str>,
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
            source: source.into(),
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
            source: source.into(),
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
            .map(|mut entry| {
                if entry.source.is_empty() {
                    entry.source = Cow::Owned(entry.stringify(false));
                }
                entry
            })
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

impl Serialize for Entry<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.stringify(false))
    }
}
impl Serialize for Metadata<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.stringify(false, " "))
    }
}
impl Entry<'_> {
    /// Decode short or unpadded metadata for display only.
    pub fn hex_digest(&self) -> Result<String> {
        const DECODER: GeneralPurpose = GeneralPurpose::new(
            &alphabet::STANDARD,
            GeneralPurposeConfig::new()
                .with_decode_padding_mode(DecodePaddingMode::Indifferent)
                .with_decode_allow_trailing_bits(true),
        );
        let digest = DECODER.decode(self.digest).map_err(|_| invalid())?;
        Ok(Hash {
            algorithm: self.algorithm.to_owned(),
            digest,
        }
        .hex_digest())
    }
    pub fn matches(&self, other: Option<&Metadata<'_>>) -> bool {
        other.is_some_and(|sri| sri.hashes(self.algorithm).any(|e| e.digest == self.digest))
    }
}

impl<'a> Metadata<'a> {
    pub fn concat(&self, other: &Self, strict: bool) -> Option<Self> {
        Self::from_entries(
            self.0
                .iter()
                .chain(&other.0)
                .filter(|e| !strict || !Entry::parse(&e.source, true).algorithm.is_empty())
                .cloned(),
        )
    }
    pub fn pick_algorithm(&self) -> &'a str {
        const ORDER: [&str; 7] = [
            "md5",
            "whirlpool",
            "sha1",
            "sha224",
            "sha256",
            "sha384",
            "sha512",
        ];
        let rank = |a: &str| ORDER.iter().position(|&b| a == b);
        self.pick_algorithm_by(|a, b| rank(b) > rank(a))
    }
    /// Returning false retains the first algorithm.
    pub fn pick_algorithm_by(&self, mut replace: impl FnMut(&str, &str) -> bool) -> &'a str {
        let mut seen = Vec::new();
        let mut pick = self.0[0].algorithm;
        for hash in &self.0 {
            let next = hash.algorithm;
            if !seen.contains(&next) {
                if !seen.is_empty() && replace(pick, next) {
                    pick = next;
                }
                seen.push(next);
            }
        }
        pick
    }
    pub fn hex_digest(&self) -> Result<String> {
        self.0[0].hex_digest()
    }

    /// Convert only the selected group to full-length digests. As in ssri,
    /// a malformed alternate cannot prevent a valid peer from matching.
    /// Never fall back to another algorithm when all preferred entries fail.
    pub fn selected(&self, algorithm: &str) -> Result<Integrity> {
        let len = crate::digest_len(algorithm)?;
        let hashes: Vec<_> = self
            .hashes(algorithm)
            .filter_map(|e| {
                let digest = STANDARD.decode(e.digest).ok()?;
                (digest.len() == len).then(|| Hash {
                    algorithm: algorithm.to_owned(),
                    digest,
                })
            })
            .collect();
        if hashes.is_empty() {
            Err(invalid())
        } else {
            Ok(Integrity(hashes))
        }
    }
    pub fn check_stream(
        &self,
        input: impl Read,
        size: Option<u64>,
        algorithms: &[&str],
    ) -> Result<StreamResult> {
        self.selected(self.pick_algorithm())?
            .check_stream_with(input, size, algorithms)
    }
}

/// Format metadata without requiring a full-length digest. Use Integrity::from_hex
/// instead when importing trusted digests for verification.
pub fn from_hex(hex: &str, algorithm: &str, options: &[&str]) -> Result<String> {
    if !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    let digest = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| invalid()))
        .collect::<Result<Vec<_>>>()?;
    Ok(Entry {
        algorithm,
        digest: &STANDARD.encode(digest),
        options: options.to_vec(),
        ..Default::default()
    }
    .stringify(false))
}

/// Text-oriented counterpart of ssri.checkData. The lockfile and cache paths
/// use the stricter Integrity parser and do not accept incomplete alternates.
pub fn check_data(data: &[u8], sri: &str, size: Option<u64>) -> Result<Hash> {
    let metadata = Metadata::parse(sri, false).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "EINTEGRITY: No valid integrity hashes",
        )
    })?;
    let selected = metadata.selected(metadata.pick_algorithm())?;
    if size.is_some_and(|size| size != data.len() as u64) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "EBADSIZE: data size mismatch",
        ));
    }
    selected.check_data(data).cloned().map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "EINTEGRITY: Integrity checksum failed",
        )
    })
}
