//! Native port of @npmcli/git reference discovery. See LICENSE.
mod lines_to_revs;
pub mod opts;
mod retry;
mod revs;
mod which;
pub use lines_to_revs::{RevDoc, Revs, lines_to_revs, valid_sha};
pub use retry::{RetryEvent, RetryOptions, RetryPolicy};
pub use revs::{
    SpawnOptions, revs, spawn, spawn_configured, spawn_with_options, spawn_with_retry,
    validate_remote,
};
pub use which::{GitBinary, NoGit, which, which_in};
mod archive;
pub use archive::checkout as clone;
pub use archive::{
    CommitMismatch, LocalCloneOptions, archive, archive_tree, checkout, checkout_local_ancestor,
    clone_local, first_parent,
};
mod errors;
mod local;
pub use errors::{GitError, GitFailure};
pub use local::{find, is_clean, is_git};
pub use revs::RevCache;
