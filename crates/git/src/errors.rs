//! npm/git/lib/make-error.js. Keep transport diagnostics out of error messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitError {
    Connection,
    Pathspec,
    Unknown,
}
impl GitError {
    pub fn classify(stderr: &str) -> Self {
        const TRANSIENT: &[&str] = &[
            "remote error: Internal Server Error",
            "The remote end hung up unexpectedly",
            "Connection timed out",
            "Operation timed out",
            "Connection reset by peer",
            "SSL_ERROR_SYSCALL",
            "The requested URL returned error: 503",
        ];
        if TRANSIENT.iter().any(|s| stderr.contains(s))
            || stderr.lines().any(|line| {
                line.split_once("Failed to connect to ")
                    .is_some_and(|(_, tail)| tail.contains(" Timed out"))
            })
        {
            Self::Connection
        } else if stderr.lines().any(|line| {
            line.split_once("pathspec ")
                .is_some_and(|(_, tail)| tail.contains(" did not match any file(s) known to git"))
        }) {
            Self::Pathspec
        } else {
            Self::Unknown
        }
    }
    pub fn should_retry(self, attempt: usize) -> bool {
        self == Self::Connection && attempt < 3
    }
}
impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Connection => "A git connection error occurred",
            Self::Pathspec => "The git reference could not be found",
            Self::Unknown => "An unknown git error occurred",
        })
    }
}
impl std::error::Error for GitError {}
