# node-semver differential test

Run this from the modpkg repository root with Node.js, Git, tar and a Rust
compiler supporting edition 2024. Use a dedicated checkout of npm/node-semver.
The required commit comes from the upstream metadata in
[Cargo.toml](../crates/node-semver/Cargo.toml).

    git clone --no-checkout https://github.com/npm/node-semver.git ../node-semver
    git -C ../node-semver checkout --detach 10745038c12c6f98e0079b3f28365f28bf74f8e2
    node tools/semver-diff.cjs ../node-semver

For an existing checkout at the pinned commit, run only the last command.
The comparison runs offline and needs no npm install. It checks HEAD and
extracts the committed Git tree to a temporary directory so local changes do
not affect the reference results. The runner uses rustc directly to compile
the dependency-free Rust crate and comparison program in that directory.
It removes the temporary files on exit.

The deterministic matrices include 28,800 subset checks with and without
prereleases and 44,544 validRange checks across all four combinations of
loose and includePrerelease. These cover wildcard order, prerelease suffixes,
comparator prefixes, whitespace, conjunctions, disjunctions and hyphens.
The comparison treats invalid ranges as a distinct outcome and checks the
exact normalized strings for valid ranges. Another 512 forward coerce cases check
partial versions, numeric and alphanumeric prerelease identifiers and
build metadata. They compare the version and build identifiers separately
because the version string omits build metadata. The 320 right-to-left
cases also check overlapping suffixes and trailing characters that occupy
one or two UTF-16 code units. The 960 minVersion rows compare the selected
version, build metadata and constructor flags for comparator ranges under all
four options. No candidate and invalid-range exceptions are distinct outcomes.

A successful run ends with the following output.

    512 forward and 320 RTL coerce cases
    960 minVersion cases
    28800 subset cases, 44544 validRange cases, 0 mismatches

A wrong revision, incomplete matrix, compilation error or comparison failure
exits nonzero. On mismatch, the first ten differences include the input,
options and both results. The Linux semver job runs this comparison independently of
the workspace build. Local builds do not run it automatically.
