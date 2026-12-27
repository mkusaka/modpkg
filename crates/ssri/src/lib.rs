//! Data integrity subset of npm/ssri v14.0.0, lib/index.js.
mod integrity_stream;
pub mod metadata;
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
// Keep the digest on the stack when the caller only needs to compare it.
fn with_digest<T>(data: &[u8], algorithm: &str, f: impl FnOnce(&[u8]) -> T) -> Result<T> {
    Ok(match algorithm {
        "sha1" => f(&Sha1::digest(data)),
        "sha256" => f(&Sha256::digest(data)),
        "sha384" => f(&Sha384::digest(data)),
        "sha512" => f(&Sha512::digest(data)),
        _ => return Err(invalid()),
    })
}
pub fn from_data(data: &[u8], algorithm: &str) -> Result<Hash> {
    with_digest(data, algorithm, |digest| Hash {
        algorithm: algorithm.into(),
        digest: digest.to_vec(),
    })
}
/// Parsed integrity metadata. Callers may name the type but cannot use
/// its private tuple constructor to bypass parsing.
///
/// ```compile_fail,E0423
/// use modpkg_ssri::Integrity;
/// fn private_constructor() {
///     let _ = Integrity(Vec::new());
/// }
/// ```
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
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut hex = String::with_capacity(self.digest.len() * 2);
        for &byte in &self.digest {
            hex.push(HEX[usize::from(byte >> 4)] as char);
            hex.push(HEX[usize::from(byte & 15)] as char);
        }
        hex
    }

    /// Check this exact digest, including the algorithm selected by the caller.
    pub fn check_data(&self, data: &[u8]) -> Result<()> {
        if with_digest(data, &self.algorithm, |digest| digest == self.digest)? {
            Ok(())
        } else {
            Err(invalid())
        }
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
    /// Compare integrity metadata using only the strongest common algorithm.
    /// This does not authenticate content. Use check_data to verify bytes.
    pub fn matches(&self, other: &Self) -> Option<&Hash> {
        let common = PRIORITY.iter().rev().find(|&&a| {
            self.0.iter().any(|h| h.algorithm == a) && other.0.iter().any(|h| h.algorithm == a)
        })?;
        self.0
            .iter()
            .find(|h| h.algorithm == *common && other.0.contains(h))
    }

    /// Add new algorithms only when every shared algorithm agrees. Perform
    /// validation first so a failed update leaves the original SRI intact.
    pub fn merge(&mut self, other: &Self) -> Result<()> {
        for algorithm in PRIORITY {
            if self.0.iter().any(|h| h.algorithm == algorithm)
                && other.0.iter().any(|h| h.algorithm == algorithm)
                && !self
                    .0
                    .iter()
                    .any(|h| h.algorithm == algorithm && other.0.contains(h))
            {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "hashes do not match, cannot update integrity",
                ));
            }
        }
        let original = self.0.len();
        for hash in &other.0 {
            if !self.0[..original]
                .iter()
                .any(|h| h.algorithm == hash.algorithm)
            {
                self.0.push(hash.clone());
            }
        }
        Ok(())
    }

    pub fn stringify(&self, strict: bool, separator: &str) -> String {
        self.0
            .iter()
            .filter(|h| !strict || h.algorithm != "sha1")
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(separator)
    }

    pub fn preferred(&self) -> &Hash {
        PRIORITY
            .iter()
            .rev()
            .find_map(|a| self.0.iter().find(|h| h.algorithm == *a))
            .unwrap()
    }
    pub fn check_data(&self, data: &[u8]) -> Result<&Hash> {
        let algorithm = &self.preferred().algorithm;
        with_digest(data, algorithm, |digest| {
            self.0
                .iter()
                .find(|h| &h.algorithm == algorithm && h.digest == digest)
        })?
        .ok_or_else(invalid)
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
    fn exact_digest_verification() {
        for algorithm in PRIORITY {
            let hash = from_data(b"verified bytes", algorithm).unwrap();
            hash.check_data(b"verified bytes").unwrap();
            assert_eq!(
                hash.check_data(b"altered bytes").unwrap_err().kind(),
                ErrorKind::InvalidData
            );
            assert_eq!(
                Integrity::from_hex(&hash.hex_digest(), algorithm)
                    .unwrap()
                    .preferred(),
                &hash
            );
        }
        let hash = Hash {
            algorithm: "unknown".into(),
            digest: vec![0; 64],
        };
        assert!(hash.check_data(b"").is_err());
    }

    #[test]
    fn hex_digest_preserves_every_nibble() {
        let hash = Hash {
            algorithm: "test".into(),
            digest: (0..=255).collect(),
        };
        let expected: String = (0..=255).map(|n| format!("{n:02x}")).collect();
        assert_eq!(hash.hex_digest(), expected);
    }

    #[test]
    fn sha256_vector() {
        assert_eq!(
            from_data(b"abc", "sha256").unwrap().to_string(),
            "sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0="
        );
    }
}
