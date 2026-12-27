//! npm/git/lib/make-error.js. Keep transport diagnostics out of error messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitError {
    Connection,
    Pathspec,
    Unknown,
}
impl GitError {
    pub fn class_name(self) -> &'static str {
        match self {
            Self::Connection => "GitConnectionError",
            Self::Pathspec => "GitPathspecError",
            Self::Unknown => "GitUnknownError",
        }
    }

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

/// A failed invocation. Retain the raw process data for programmatic inspection,
/// but do not include arguments, URLs or stderr in diagnostic output.
pub struct GitFailure {
    pub kind: GitError,
    pub command: std::ffi::OsString,
    pub args: Vec<std::ffi::OsString>,
    pub output: std::process::Output,
}

impl GitFailure {
    pub fn new(command: &std::process::Command, output: std::process::Output) -> Self {
        Self {
            kind: GitError::classify(&String::from_utf8_lossy(&output.stderr)),
            command: command.get_program().to_owned(),
            args: command.get_args().map(ToOwned::to_owned).collect(),
            output,
        }
    }
}

impl std::fmt::Display for GitFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "EGIT: {}", self.kind)
    }
}
impl std::fmt::Debug for GitFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for GitFailure {}
