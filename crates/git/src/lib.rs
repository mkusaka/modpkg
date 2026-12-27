//! Native port of @npmcli/git reference discovery. See LICENSE.
mod lines_to_revs;
mod revs;
pub use lines_to_revs::{RevDoc, Revs, lines_to_revs, valid_sha};
pub use revs::{revs, validate_remote};
mod archive;
pub use archive::{archive, archive_tree, checkout};
mod errors;
mod local;
pub use errors::{GitError, GitFailure};
pub use local::{find, is_clean, is_git};
pub use revs::RevCache;
