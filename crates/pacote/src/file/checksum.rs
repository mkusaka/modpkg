//! npm/pacote checksum diagnostics. Text-level SRI parsing is only for
//! describing rejected inputs. It does not authorize a cache or archive read.
use modpkg_ssri::{
    from_data,
    metadata::{Entry, Metadata},
};
use serde_json::{Value, json};
use std::fmt;

#[derive(Debug)]
pub struct ChecksumError {
    pub code: &'static str,
    pub message: String,
    pub algorithm: String,
    pub expected: Vec<Value>,
    pub found: Value,
    pub sri: Value,
    pub size: usize,
}

impl ChecksumError {
    pub(super) fn describe(input: &str, bytes: &[u8]) -> Option<Self> {
        let metadata = Metadata::parse(input, false)?;
        let algorithm = metadata.pick_algorithm();
        let hash = from_data(bytes, algorithm).ok()?.to_string();
        let size = bytes.len();
        let wanted = metadata
            .hashes(algorithm)
            .map(|entry| entry.stringify(false))
            .collect::<Vec<_>>()
            .join(",");
        let canonical = metadata.stringify(false, " ");
        let mut sri = json!({});
        for item in input.split_whitespace() {
            let entry = Entry::parse(item, false);
            if entry.algorithm.is_empty() {
                continue;
            }
            let entries = &mut sri[entry.algorithm];
            if entries.is_null() {
                *entries = json!([]);
            }
            entries.as_array_mut()?.push(json!({
                "source":entry.source, "algorithm":entry.algorithm,
                "digest":entry.digest, "options":entry.options,
            }));
        }
        let expected = sri[algorithm].as_array()?.clone();
        let digest = hash.split_once('-')?.1;
        let found = json!({(algorithm): [{
            "source":hash, "algorithm":algorithm,
            "digest":digest, "options":[],
        }]});
        Some(Self {
            code: "EINTEGRITY",
            message: format!(
                "{canonical} integrity checksum failed when using {algorithm}: wanted {wanted} but got {hash}. ({size} bytes)"
            ),
            algorithm: algorithm.to_owned(),
            expected,
            found,
            sri,
            size,
        })
    }
}

/// `message` remains suitable for the existing string API. Detailed fields
/// belong to the requesting caller and are never printed automatically.
#[derive(Debug)]
pub struct FileFetchError {
    pub message: String,
    pub checksum: Option<Box<ChecksumError>>,
}

impl fmt::Display for FileFetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for FileFetchError {}
