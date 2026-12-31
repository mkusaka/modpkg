# modpkg

A work-in-progress Rust port of the npm CLI. The executable is `mod`. The npm
distribution is named `@modpkg/cli`. There is no runtime fallback to npm.

See the [roadmap and completion criteria](ROADMAP.md).

**Experimental.** Use disposable checkouts. Installing packages can replace
`node_modules`, change manifests and lockfiles, and run project scripts.
Compatibility with npm is incomplete. In particular, do not depend on policy
parity, credential handling, private registries or lifecycle parity in production.

## Development

Use rustup, Node 24, Python 3.11+, Git, CMake and a native compiler toolchain.
On x86-64 Linux or Apple Silicon macOS, run:

```sh
bash scripts/setup.sh
bash scripts/upstream.sh
python3 tools/porting.py --fetch
cargo +ohm check --workspace
cargo +ohm build --workspace
./target/debug/mod --help
```

The Ohm installer registers a development toolchain. Use official stable Cargo
for CI and releases. On platforms without Ohm use the official toolchain directly.

```sh
cargo fmt --all --check
cargo check --workspace --locked --all-targets
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo build --workspace --locked
cargo nextest run --workspace --locked
cargo test --workspace --locked --doc
```

## Scope

- Read and edit project fields with `mod pkg get`, `set` and `delete`.
- For supported registry projects, use `mod install`, `mod update`,
  `mod uninstall` and `mod ci`. Local directory links must stay in the project.
  Use `--lockfile-version=1`, `2` or `3` for ordinary registry installs.
  Text patches and declarative `packageExtensions` use v4. With `--omit-lockfile-registry-resolved`, registry
  tarball URLs are omitted while the lock's integrity digest is retained.
- Use `mod ci --workspace <name>` for a workspace and its transitive
  dependencies. Add `--include-workspace-root` to include root dependencies.
  Use `--workspaces` for all members or `--no-workspaces` for the root.
  Run these commands at the project root.
- Use `mod ci --audit` to send the installed dependency names and versions
  to the configured registry's bulk advisory endpoint. Unlike npm, this
  requires an explicit audit setting. Offline runs skip the request.
- Inspect dependency trees with `mod ls`, `mod explain` and a subset of
  `mod query` selectors. Registry lookup and local packing are partial.
- Use `mod run <script> -- <args>` to run project scripts.
- Select workspace manifests with repeated `-w <name>` during registry edits.
  Nested workspace dependencies are staged with rollback on install failure.
- Install registry packages or local archives using `mod install -g <spec>`
  and remove matching packages with `mod uninstall -g <name>`. Use an isolated
  absolute `--prefix`. Reinstalling a recognized package stages the replacement
  before retiring the old installation. Unexpected directories, links and
  unrelated executable collisions are rejected.
  Use `mod install -g short@npm:abbrev@1.1.1` to install or refresh an
  explicit alias. Changing the target of an existing alias returns `EEXIST`.
  Use `mod update -g <name>` for a single registry package or `mod update -g`
  to scan the prefix for installed packages, skipping links and aliases.
  Named global removals retire a matching package link without walking its
  target. Inferred removal requires the link to point to the current project.
  Removal of aliases is unsupported.
- Inspect advisories with `mod audit`. Preview repairs with `mod audit fix --dry-run`.
  Repairs require an in-range version, unchanged outgoing dependency requirements
  and a second advisory check. Use `--package-lock-only` to skip reinstallation.
- Preview with `mod install --dry-run --ignore-scripts --json` or
  `mod publish --dry-run --ignore-scripts`. As in npm, a dry run of
  `install`, `ci` or `publish` can still execute project lifecycle hooks.
  `install --package-lock-only` also runs project hooks. Use
  `--ignore-scripts` to skip them. The composite commands `it` and
  `cit` still run the requested test even with `--ignore-scripts`.
- `mod publish --registry <url>` and `mod dist-tag add` or `rm` can write to
  a registry. A single directory publish, stage or single-package unpublish
  can also use a literal HTTPS registry in your user npmrc with credentials
  scoped to that exact registry path. A project npmrc or publishConfig alone
  cannot authorize a new destination. Use --dry-run to preview changes.
  A publish accepts one directory or archive. Removing the final version requires
  `--force`. Tests use loopback servers. No production publish has been tested.
- Run `mod help` for the current command list and `mod help <command>` for local guidance.
  Named commands display the pinned npm reference with `--help` or `--usage`.
  Some reference options are still unavailable in mod.
- Options, diagnostics, output, edge cases and command coverage differ from npm.
  A successful local test suite does not certify npm compatibility.

Local archive dependencies can refer to other in-project archives relative to
the parent archive. Leading parent components can reach siblings inside the
project. Escaping the project and symlinked archives are rejected.

Use `--install-strategy=linked` for the isolated store layout. An explicit
`mod install --install-strategy=linked --ignore-scripts file:../external-pkg`
can link a sibling directory whose package name matches its folder. Repeat
the explicit request when reinstalling. A saved lock entry alone cannot
authorize reading the sibling. This supports leaf packages without binaries.
External dependency trees, executable links and external build scripts
remain unsupported in this layout.

Workspace discovery supports one-of patterns such as `@(apps|packages)/*`,
nested unions such as `@(apps|@(packages|tools))`, empty alternatives
such as `pkg@(-core|)`, optional groups such as `pkg?(-core|-extra)`,
and adjacent groups such as `@(app|lib)-@(core|ui)`.
Nested combinations of ASCII letters, digits, hyphens and underscores are
supported. Mixed nested operators and wildcard/dot arms in nested
concatenations are not covered by this support. There
are also gaps in binary patches, workspace selection, diagnostics and
traversal order. Deep `ls` output can expand a shared package
under a different parent. A locked optional peer conflict can be retained
offline without the warning emitted by npm. See the [upstream test inventory](tools/porting.py)
to compare the available test files.

## Optional signature verification

`mod audit signatures` checks registry metadata for installed versions. It
does not hash files in `node_modules`. Default builds fetch public signing
keys directly from the registry and cannot verify Sigstore attestations.

To try the experimental Sigstore client, set `PROJECT` to the project to
inspect. Set `EXPECTED_IDENTITY` and `EXPECTED_ISSUER` to values you have
independently confirmed. Run these commands from the modpkg source tree.

```sh
cargo +ohm build --locked -p modpkg-cli --features sigstore-tuf
MOD="$PWD/target/debug/mod"
cd "${PROJECT:?set PROJECT to the project directory}" || exit 1
"$MOD" audit signatures --json --include-attestations \
  --provenance-identity="$EXPECTED_IDENTITY" \
  --provenance-issuer="$EXPECTED_ISSUER"
```

One exact identity and issuer apply to the whole invocation. A registry
signature alone cannot satisfy an attestation policy. Packages without
attestations can still pass registry signature checks. Review the
`verified` array for the packages whose provenance you require.

The client refreshes Sigstore TUF metadata online. It requests keys
from the registry only when authenticated metadata has no key target for
that registry. Direct keys cannot authorize keyed attestations. Failed
metadata refreshes, missing proof of log inclusion and mismatched signers
prevent verification. The offline tests use a local registry and a signed
fixture. They do not exercise the public mirror or establish compatibility
with every bundle version.

## Testing against npm

The reference is npm 12.2.3. `scripts/upstream.sh` keeps the archived npm/npm
and the pinned npm/cli repositories outside this checkout. Dependency revisions
are recorded in Cargo manifests. `tools/porting.py --json` inventories Git source
and test files, including upstream files with no Rust equivalent. File counts
are not a coverage percentage.

```sh
npm install --prefix target/oracle --ignore-scripts --no-audit --no-fund npm@12.2.3
oracle=target/oracle/node_modules/npm/bin/npm-cli.js
python3 tools/compatibility.py target/debug/mod "$oracle"
python3 tools/tarball-parity.py target/debug/mod "$oracle"
python3 tools/workspace-flags.py target/debug/mod "$oracle"
MODPKG_NPM_ORACLE="$PWD/$oracle" cargo nextest run --locked -p modpkg-cli --test reify_workspace
python3 tools/npm-monorepo.py target/debug/mod "$oracle" ../upstream/cli
cargo +ohm build --release --locked --bin mod
python3 tools/bench.py target/release/mod "$oracle" --runs 9 --count 100 --compare-serial
```

The offline archive comparison generates local packages and compares file
bytes, modes, launcher targets and both lockfiles. It exercises duplicate
entries, legacy directories, CRLF hashbangs and disabled bin linking. The
generated probe checks its own path, arguments and exit code. On Windows
it runs through cmd, PowerShell and Git Bash.

Windows launchers preserve the Node switches `--enable-source-maps`,
`--trace-warnings` and `--trace-deprecation`. Other interpreter switches and
environment assignments remain unsupported. The archive comparison passed
on [Linux](https://github.com/mkusaka/modpkg/actions/runs/52329557318/job/161844778398),
[macOS](https://github.com/mkusaka/modpkg/actions/runs/52329557281/job/161844778792)
and [Windows](https://github.com/mkusaka/modpkg/actions/runs/52329557281/job/161844779401)
at `eed7b958`.

The workspace flags test seeds a loopback registry with synthetic packages,
then stops it before running 206 offline comparisons. It checks full installed
trees and the public and hidden lockfiles for hoisted and linked installs,
omission policies, manifest edits and repeated installs. Run the same command
with `--joint-optional` to check 64 additional offline `ci` cases separately.
Use `--peer-aliases` for 24 fresh workspace installs with conflicting root and
nested alias versions, optional and required peers, and omission controls.
Six additional installs check ranged and tagged aliases bound to different
registry identities in sibling branches. The disjoint-range control reports
HTTP 404 probe counts separately from installed-tree parity. These use a
loopback fixture registry and compare both lockfiles without normalization.
Two optional packages fail independent OS and engine checks while sharing
a dependency cycle. The cycle has no surviving consumer or is still needed
through a production, development or peer dependency. Each layout runs with
both lock-entry orders and all eight omission policies.

Eighteen cases use `--install-strategy=linked --workspace=beta` with and
without `--include-workspace-root`. Fresh `ci` and `install` each run with
default dependencies and with each of `dev`, `optional` and `peer` omitted
in turn. Two more runs reuse an existing tree. Without the root, a fresh
install creates links for the selected member and leaves out the root's
links to shared store packages. The hidden lock describes the full ideal
layout even when only one member is installed. The replay checks that
matching root links survive. Two more linked comparisons use
`--workspaces=false` to check that fresh installs keep root dependencies
and omit the two members that the root does not depend on.

The separate `reify_workspace` integration tests check eight linked
installs where the root explicitly depends on a member. In that case
`--workspaces=false` retains the member and its required dependencies.
The tests compare link destinations and both lockfiles with npm, including
when `--omit=dev` excludes a member listed in the root's `devDependencies`.

The same tests compare 30 linked dry-run reports with npm. The 22 plain
text comparisons check ordered actions and totals, excluding only elapsed
time. The eight JSON comparisons check complete records, including absolute
store paths. Link actions appear in text output without increasing the
package count. A repeated preview also checks that switching two links
between valid store targets reports the needed repair without applying it.

Eight cases start from npm's installed workspace links and run `prune` with
and without `--omit=dev`. Six add untracked packages under the root and a
member. They cover project-wide pruning, `--workspace=beta` and the same
selection with `--include-workspace-root`. The root option includes its
dependency edges but leaves unrelated root entries alone. The remaining
two cases use `--workspaces=false`. npm removes workspace links and private
dependencies from disk while retaining their out-of-scope records in the
hidden lockfile. The comparison checks both results independently.

The same workflow sets `MODPKG_NPM_ORACLE` for CLI integration tests.
These compare project `.npmrc` selectors and command-line overrides with
npm for `ls`, `fund`, `explain`, `run --json` listings, `pack --dry-run`
filenames, `pkg get`, project versions and local `diff --diff-name-only`
output. The tests compare complete `query` records for workspaces and their
dependencies in both locked trees and physical trees with directory links.
SBOM checks cover selected SPDX and CycloneDX package names and root types.
A loopback registry records `outdated` requests and supplies synthetic
versions for comparisons of JSON output and exit codes.

A local script records pre- and post-hook order, working directories,
the first executable search path and arguments after `--`. The comparison
also checks that `--ignore-scripts` runs only the explicitly requested
script. Separate Rust tests ensure that `run` and `exec` write markers
only in the chosen directory and that `pkg set` and `version` preserve
unselected manifests. The edit tests disable version hooks, Git tags
and workspace installation updates.

The monorepo test copies npm's own lockfile and workspace manifests to an
empty directory. It compares dry-run package paths, names and versions with
and without development, optional and peer dependencies across all eight
combinations. It also compares repeated offline lock-only installs, including
the byte-level rewrite under `--legacy-peer-deps`. It does not download the
dependency tree. See [the SemVer comparison](tools/semver-diff.md) for the
separate range normalization and inclusion checks.

The differential test checks local help against the command list in the pinned npm release. It uses isolated projects and a loopback registry and
compares package queries, installed payload files, lock mismatch rejection,
offline replay, range and alias edits, audit repair and multi-workspace edits.
It also checks the global install, update and removal cycle in a temporary prefix. The payload comparison includes the hidden lockfile. The benchmark uses small generated packages, disables
scripts and npm audit, removes installed modules before each sample and reports
wall-clock times. Tool order rotates on every round. By default the extraction limit is
twice the available CPU count (8–16) online and one per CPU (up to four)
offline. Across sustained batches, the worker count drops when launching
threads takes at least half of the batch time and grows when it takes at
most a quarter. The hard limit is 16 workers. Use `--maxsockets=1` for the serial
baseline. Add `--delay-ms 20` to delay each loopback archive response by
20 milliseconds. Set `--delay-every 8` to delay only every eighth response,
starting with fixture zero. Use `--baseline path/to/mod` for a previous build.
Warm trials always use offline mode. To include Bun, append
`--bun /path/to/bun`. Bun runs `install --no-save` and imports the npm lock
in memory each time. The harness rejects a new Bun lock or changes to the
npm lock. After timing it compares the root manifest and all installed paths,
file bytes, permissions and link targets for Bun as well; only an absent npm
hidden lock is allowed for Bun. Use `--count 16 --unique 2 --delay-ms 25` to install 16 names from two
archives. The benchmark compares the npm and mod installation trees and
counts loopback downloads outside the timing measurements. It rejects
redundant cold downloads by mod and any warm downloads by mod. On Linux
and macOS, `--resources` records peak resident memory, CPU time and block
I/O for each child process. The measurement helper starts outside the timed
interval. Run the Rust workflow manually for a stable Cargo release benchmark
after the OS matrix passes.

To exercise real registry interoperability, run the following in an environment
with network access. The script creates and removes a temporary React, Express, Vite and
TypeScript project. It checks byte-for-byte manifest and lockfile stability
through an offline install, clean installs, rendering, compilation, dependency
addition and a final npm clean install. It also resolves Express from two
empty directories and compares the manifest, visible lock and hidden lock
byte for byte.

```sh
node tools/interop.cjs target/debug/mod "$oracle"
```

## Real project builds

The [project workflow](.github/workflows/projects.yml) installs pinned
checkouts on ephemeral Linux runners and compares npm and mod installation
trees, including both lockfiles. It also compares project files before and
after `ci`, including ignored outputs outside `.git` and `node_modules`.
Regular files must match by SHA-256 and mode. Symlinks must have the same
literal target.

For actions/checkout and typicode/lowdb, install scripts are enabled with
`HUSKY=0`. Both package managers run the checkout build and each project's
test suite. The build comparison includes emitted JavaScript and generated
documentation. Each test command must pass. The workflow does not compare
test runner logs or verify Git hook installation.

For actions/labeler, install scripts are disabled. Both checkouts run
the pinned TypeScript and ncc build, then Jest with npm configured for
offline operation. The workflow compares all project files after both
stages. It checks the number of tests per suite and compares passing
test names, retaining duplicate titles for parameterized cases. The
project's tests use mocked GitHub clients.

For homebridge/homebridge-plugin-template, install scripts are disabled.
Both npm and mod run the project's lint and TypeScript build commands
offline. The workflow compares every emitted file by content and tests
plugin registration against a synthetic Homebridge API. This template has
no upstream test script. The full corpus below disables scripts.

[Run 52315206584](https://github.com/mkusaka/modpkg/actions/runs/52315206584)
matched both lockfiles and every installation entry in each project. Project
files outside the installed dependencies and Git metadata stayed unchanged
during clean installation. Both runners passed the following checks.

| Pinned project | Installation entries | Verified on npm and mod |
| --- | ---: | --- |
| actions/checkout | 16,734 | 133 matching project entries after build and 128 passing tests |
| actions/labeler | 11,453 | 127 matching project entries after build and 130 passing tests across five suites |
| typicode/lowdb | 819 | 27 passing tests |
| homebridge/homebridge-plugin-template | 33,446 | Lint, build, 12 matching output files and plugin registration |

### Additional offline project checks (opt-in)

[The bounded project checker](tools/locked-project-checks.py) compares native
and npm installs, both locks, and unchanged sources on five more pinned projects:
25 Navigation tests, 53 syntax highlighting tests, 44 RSS tests plus four outputs from its locked local
Eleventy renderer, Azure/cli's authored TypeScript build, and Octokit's
16-file package build and 16 Vitest cases after its Prettier pretest. The renderer is
not the RSS sample's unversioned npx command. Azure/cli has no real test script.

```sh
python3 tools/locked-project-checks.py target/debug/mod "$oracle" --allow-downloads
```

Downloads are restricted to setup; each measured run uses a separate offline
cache. To reuse prepared inputs without any download, pass `--archives DIR`
and `--seed-cache DIR` instead. Repeat `--project` with `navigation`, `highlight`, `rss`,
`azure` or `octokit` to select a subset. The Octokit check uses a POSIX host. This checker is not part of the default CI run.

## Full installation comparison

Use Linux, Python 3.12+, Node 24.24.0 and npm 12.2.3. Set `oracle` as above.
Each entry in [projects.txt](tools/projects.txt) pins a repository and commit.
The default selection is Axios, jQuery and npm CLI. The full set contains
87 projects. The Rust workflow runs the default set on every push and the
full set on manual dispatch. The **Full installation comparison** workflow
also runs the full set in four shards on changes to the project list,
comparison tools, workflow, reify.rs, workspace_modules.rs or shrinkwrap modules. Each shard runs `ci`, `install` and `ci --omit=dev` on
separate fresh copies of each pinned archive. Each result includes the
command, omission policy, counts by entry type and SHA-256 digests for both locks
and the complete comparison. The tree digest covers sorted JSON lines of
relative paths, file modes and content hashes or literal link targets. A lock mismatch
reports changed package keys or the first differing byte when the package
tables compare equal.

```sh
archives=target/tree-archives
python3 tools/tree-parity.py target/debug/mod "$oracle" --jobs 2 --archives "$archives" \
  --npm-checkout ../upstream/cli
python3 tools/tree-parity.py target/debug/mod "$oracle" --jobs 2 --archives "$archives" --production
python3 tools/tree-parity.py target/debug/mod "$oracle" --jobs 2 --archives "$archives" --install
python3 tools/tree-parity.py target/debug/mod "$oracle" --all --jobs 2 --archives "$archives" --diffs target/tree-diffs
python3 tools/lifecycle-parity.py target/debug/mod "$oracle"
```

The optional `--npm-checkout` flag uses the clean checkout prepared by
`scripts/upstream.sh`. For a new path with an existing parent directory,
the harness fetches the pinned npm CLI commit into a shallow checkout.
It verifies `HEAD` against `projects.txt` and creates a Git archive from
that commit. The Rust workflow uses the same checkout for the monorepo
comparison. Each extraction checks the archive's commit ID, including
replays from `--archives`. Use a fresh archive directory when pins change.

Each comparison starts with two clean copies of the same archive.
The harness runs npm first, then mod using the warmed cache. Both use
`--prefer-offline` to compare equivalent cache policies. The default set
also runs with development dependencies omitted and with ordinary install.
Clean installs must leave the root manifest and public lock unchanged.
Ordinary installs compare the two clients’ resulting files, including updates
to any previously checked-in dependencies. Both disable scripts,
audit and funding requests. Two pinned Actions repositories require
`--allow-remote=all` for a Microsoft feed. Socket.IO requires
`--allow-git=root` and online access for a pinned GitHub dependency.
These exceptions apply to the named revisions only.

The comparison includes every path under every node_modules directory, the
root manifest and public lock. It checks entry type, Unix permissions, literal
symlink targets and SHA-256 of regular files, including the raw hidden lock.
No JSON reformatting or path filtering is applied inside node_modules.
An empty project can legitimately have no node_modules directory. Ownership
and timestamps are outside the comparison. Each JSON output line records the
revision and either a failure or the entry count and hidden lock digest.
Any install error or difference fails the run.

The separate lifecycle comparison enables scripts only for a locally generated
package and checks both allow and deny policies. It compares hook order,
script output, bin links and installed files during clean and repeated
installs. The three dependencies hooks run when the tree changes and stay
silent on an unchanged second install. An offline archive fixture promotes
a transitive dependency to a direct one and verifies that incremental install
preserves user cache files while ci removes them. The workspace fixture
adds lifecycle scripts after lock generation and checks hook order, hidden
metadata and empty module directories across ci, install and a second ci. See [upstream test ports](tools/test-ports.md)
for how to review and validate translated assertions.

## Local distribution test

```sh
bash tools/smoke-npm.sh
```

This stages a local host binary and launcher. It does not publish any packages.
Do not distribute an experimental-toolchain build.

## Licensing

Original project code is MIT licensed. Ported code retains its upstream
license. See each crate's Cargo manifest and license files. The CLI contains
modified Rust translations of npm CLI code under the Artistic License 2.0.
