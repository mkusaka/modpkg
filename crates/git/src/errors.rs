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
        // Both .* captures stop at JavaScript line terminators. A bare
        // CR between Git progress updates is a boundary too.
        let lines = || stderr.split(['\r', '\n', '\u{2028}', '\u{2029}']);
        if TRANSIENT.iter().any(|s| stderr.contains(s))
            || lines().any(|line| {
                line.split_once("Failed to connect to ")
                    .is_some_and(|(_, tail)| tail.contains(" Timed out"))
            })
        {
            Self::Connection
        } else if lines().any(|line| {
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

// npm/git v8.0.0 test/make-error.js "only transient connection errors
// are retried" and "throw matching error for missing pathspec".
#[test]
fn progress_updates_do_not_complete_an_unrelated_git_error() {
    for sep in ['\r', '\n', '\u{2028}', '\u{2029}', '\u{85}'] {
        let failed = format!("Failed to connect to repo{sep}progress Timed out");
        let missing = format!("pathspec foo{sep}bar did not match any file(s) known to git");
        if sep == '\u{85}' {
            assert_eq!(GitError::classify(&failed), GitError::Connection);
            assert_eq!(GitError::classify(&missing), GitError::Pathspec);
        } else {
            assert_eq!(GitError::classify(&failed), GitError::Unknown);
            assert_eq!(GitError::classify(&missing), GitError::Unknown);
        }
        let retry = format!("{missing}{sep}Connection timed out");
        assert!(GitError::classify(&retry).should_retry(1));
    }
}
