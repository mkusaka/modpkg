//! Optional source-preserving representation of npm's SemVer class.
use crate::{Error, Options, SemVer};
use std::fmt;

/// Keep the exact constructor input alongside the normalized version.
/// Range parsing can continue to use the smaller [`SemVer`] directly.
#[derive(Clone, Debug)]
pub struct RawSemVer {
    parsed: SemVer,
    version: String,
    raw: String,
}

impl RawSemVer {
    pub fn parse(input: &str) -> Result<Self, Error> {
        Self::parse_with(input, Options::default())
    }

    pub fn parse_with(input: &str, options: Options) -> Result<Self, Error> {
        let parsed = SemVer::parse_with(input, options)?;
        Ok(Self {
            version: parsed.to_string(),
            parsed,
            raw: input.to_owned(),
        })
    }

    pub fn parsed(&self) -> &SemVer {
        &self.parsed
    }

    /// Normalized version without build metadata.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Original input until the first increment, then the full updated version.
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// Update the parsed and textual forms together, preserving build identifiers.
    pub fn inc(&mut self, release: &str, id: &str, base: Option<bool>) -> Result<(), Error> {
        let mut next = self.parsed.clone();
        next.inc(release, id, base, self.parsed.options)?;
        self.version = next.to_string();
        self.raw.clone_from(&self.version);
        if !next.build.is_empty() {
            self.raw.push('+');
            self.raw.push_str(&next.build.join("."));
        }
        self.parsed = next;
        Ok(())
    }
}

impl fmt::Display for RawSemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.version())
    }
}
