//! Shared npm publication notices and provider-specific signing.
use super::Build;
#[cfg(feature = "sigstore-tuf")]
mod transport;
#[cfg(feature = "sigstore-tuf")]
pub use transport::Signing;

impl Build {
    fn notices(self, index: u64) -> (String, [String; 2]) {
        let url = format!("https://search.sigstore.dev/?logIndex={index}");
        let messages = [
            format!(
                "Signed provenance statement with source and build information from {}",
                self.name()
            ),
            format!("Provenance statement published to transparency log: {url}"),
        ];
        (url, messages)
    }

    fn name(self) -> &'static str {
        match self {
            Self::Github => "GitHub Actions",
            Self::Gitlab => "GitLab CI",
        }
    }
}

#[cfg(test)]
mod upstream;
