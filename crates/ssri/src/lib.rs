//! Data integrity subset of npm/ssri v14.0.0, lib/index.js.
mod integrity_stream;
use base64::{Engine, engine::general_purpose::STANDARD};
pub use integrity_stream::{IntegrityStream, StreamResult, from_stream};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};
use std::io::{Error, ErrorKind, Result};
const PRIORITY: [&str; 4] = ["sha1", "sha256", "sha384", "sha512"];
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Hash {
    pub algorithm: String,
    pub digest: Vec<u8>,
}
impl std::fmt::Display for Hash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}-{}", self.algorithm, STANDARD.encode(&self.digest))
    }
}
fn invalid() -> Error {
    Error::new(
        ErrorKind::InvalidData,
        "EINTEGRITY: invalid or mismatched digest",
    )
}
fn digest_len(algorithm: &str) -> Result<usize> {
    match algorithm {
        "sha1" => Ok(20),
        "sha256" => Ok(32),
        "sha384" => Ok(48),
        "sha512" => Ok(64),
        _ => Err(invalid()),
    }
}
pub fn from_data(data: &[u8], algorithm: &str) -> Result<Hash> {
    let digest = match algorithm {
        "sha1" => Sha1::digest(data).to_vec(),
        "sha256" => Sha256::digest(data).to_vec(),
        "sha384" => Sha384::digest(data).to_vec(),
        "sha512" => Sha512::digest(data).to_vec(),
        _ => return Err(invalid()),
    };
    Ok(Hash {
        algorithm: algorithm.into(),
        digest,
    })
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Integrity(Vec<Hash>);
impl std::fmt::Display for Integrity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (index, hash) in self.0.iter().enumerate() {
            if index != 0 {
                f.write_str(" ")?;
            }
            write!(f, "{hash}")?;
        }
        Ok(())
    }
}
impl Hash {
    pub fn hex_digest(&self) -> String {
        self.digest.iter().map(|b| format!("{b:02x}")).collect()
    }
}
impl Integrity {
    pub fn from_hex(hex: &str, algorithm: &str) -> Result<Self> {
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) || hex.len() != digest_len(algorithm)? * 2 {
            return Err(invalid());
        }
        let digest = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| invalid()))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self(vec![Hash {
            algorithm: algorithm.into(),
            digest,
        }]))
    }
    /// Alternate hashes are eligible only at the strongest supported algorithm.
    pub fn candidates(&self) -> impl Iterator<Item = &Hash> {
        let algorithm = &self.preferred().algorithm;
        self.0.iter().filter(move |h| &h.algorithm == algorithm)
    }

    pub fn parse(sri: &str) -> Result<Self> {
        let mut hashes = vec![];
        for item in sri.split_ascii_whitespace() {
            let Some((algorithm, encoded)) = item.split('?').next().unwrap().split_once('-') else {
                continue;
            };
            if !PRIORITY.contains(&algorithm) {
                continue;
            }
            let digest = STANDARD.decode(encoded).map_err(|_| invalid())?;
            if digest.len() != digest_len(algorithm)? {
                return Err(invalid());
            }
            hashes.push(Hash {
                algorithm: algorithm.into(),
                digest,
            });
        }
        if hashes.is_empty() {
            return Err(invalid());
        }
        Ok(Self(hashes))
    }
    pub fn preferred(&self) -> &Hash {
        PRIORITY
            .iter()
            .rev()
            .find_map(|a| self.0.iter().find(|h| h.algorithm == *a))
            .unwrap()
    }
    pub fn check_data(&self, data: &[u8]) -> Result<&Hash> {
        let hash = from_data(data, &self.preferred().algorithm)?;
        self.0.iter().find(|h| **h == hash).ok_or_else(invalid)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    // npm/ssri test/check.js checkData cases.
    #[test]
    fn check_data() {
        let data = include_bytes!("lib.rs");
        let hash = from_data(data, "sha512").unwrap();
        let sri = Integrity::parse(&format!("{hash}?foo")).unwrap();
        assert_eq!(sri.check_data(data).unwrap(), &hash);
        assert!(sri.check_data(b"bad").is_err());
        assert!(Integrity::parse("").is_err());
    }
    #[test]
    fn strongest_wins() {
        let weak = from_data(b"a", "sha1").unwrap();
        let strong = from_data(b"b", "sha512").unwrap();
        let alt = from_data(b"a", "sha512").unwrap();
        assert!(
            Integrity::parse(&format!("{weak} {strong}"))
                .unwrap()
                .check_data(b"a")
                .is_err()
        );
        assert_eq!(
            Integrity::parse(&format!("{strong} {alt}"))
                .unwrap()
                .check_data(b"a")
                .unwrap(),
            &alt
        );
    }
    #[test]
    fn sha256_vector() {
        assert_eq!(
            from_data(b"abc", "sha256").unwrap().to_string(),
            "sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0="
        );
    }
}
