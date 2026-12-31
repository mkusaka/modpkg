# npm compatibility roadmap

The release scope covers phases 0 through 6, including every CLI, performance
and compatibility priority below. Phase 7 (extensions, agent features and
additional developer tools) is deferred. A passing subset, a command name in
help or a completed worker does not close a phase.

Keep the pinned npm package boundaries and algorithms, including Arborist.
Translate upstream tests alongside each change, with attributable assertions
and fixtures. Never delegate package management to npm at runtime. npm is a
test oracle. User-authored scripts may invoke tools of their choice.

## Phase gates

| Phase | State | Required evidence |
| --- | --- | --- |
| 0 Foundation | Established | Workspace, pinned references, Ohm local check/build, stable Cargo CI, Clippy, Nextest, doctests, case inventory and reproducible differential runs |
| 1 Core libraries | Partial | Port and validate node-semver, npm-package-arg, npm-pick-manifest, ssri, package-json, map-workspaces and supporting packages |
| 2 Registry, cache and fetch | Partial | config, cacache, npm-registry-fetch, git and pacote parity including offline, auth, errors, integrity and source selection |
| 3 Installation utilities | Partial | run-script, bin-links, cmd-shim and filesystem behavior, permissions, signal forwarding and platform-specific tests |
| 4 Arborist | Partial | All graph, resolver, hoist, flag, lock, reify, prune and dedupe cases ported and passing, including workspaces and conflicting peers |
| 5 npm CLI | Partial | All CLI groups below, no fallback, matching process results and real project builds and tests |
| 6 Performance | Partial | Complete all 21 investigations below, publish reproducible baseline and outcome, keep compatibility gates green |
| 7 Extensions | Deferred | Outside the current scope |

## Verification status

### Local comparison on df0dc842

The [tested tree](https://github.com/mkusaka/modpkg/commit/df0dc84253182a1575421ce91dc3f60e9b8875618f77a6b0989c93d088b115c0)
passed the pinned Ohm workspace check/build and official Rust formatting,
workspace build, all-target Clippy with warnings denied, and workspace
doctests on Linux x86_64. The full stable Nextest run on this exact tree
passed 6,064 tests with zero skips. Its 71 disjoint batches covered all
646 test binaries listed by Cargo (28 libraries, two binaries and 616
integration-test targets). This is Linux evidence for this revision, not
a whole-workspace result for the later revisions in the table below.

- The [pinned semver matrix](tools/semver-diff.md) matched all 75,136
  results, including 960 minVersion comparisons.
- [lowdb](https://github.com/typicode/lowdb/tree/6a6a4398) matched all 819
  installed entries and both lockfiles byte for byte. Both clients passed
  the same 27 project tests. This is one real project, not all 87 corpus
  projects.
- The loopback comparison qualified npm 12.2.3, mod and Bun 1.5.0 on 12
  aliases of three archives with four additional files each. All 18 cold
  and warm installs matched the expected payload. Warm runs made no HTTP
  requests. This debug-build smoke test is not a latency baseline.
- npm-package-arg now resolves dotted file URLs using npm's home shorthand.
  End-to-end installation remains distinct: pacote rejects local archive
  specs containing the literal `~` component with `EINVALIDFILE`, while
  npm accepted the corresponding local archive in the checked fixture.

| Later revision | Affected Linux Nextest | Additional local controls |
| --- | ---: | --- |
| [620e4313](https://github.com/mkusaka/modpkg/commit/620e431352ed2cba330772ae67b799a974b7f32bc2f18830b438f96d544b8526) | 683 passed, 0 skipped | 206 offline workspace installations plus eight directory-link comparisons; complete installed trees and both lockfiles |
| [23d1d3ab](https://github.com/mkusaka/modpkg/commit/23d1d3abef0ba10d8586b427e318a1cbd0c52b23996a41c70b288274b52752db) | 529 passed, 0 skipped | The original 206 controls plus 64 separate joint optional-dependency failure replays |
| [2733a5df](https://github.com/mkusaka/modpkg/commit/2733a5dff5ceffa01d68acc35e74965282c577ab2144a292f51cc13e5a5d67f2) | 247 passed, 0 skipped | 32 order-balanced loopback installs and nine lowdb offline samples across npm, mod and Bun; these install-only samples disabled scripts |

Joining all 71 disjoint Linux test logs on df0dc842 with the repository's
[port ledger checker](tools/port-results.py) observed 4,736 of 4,743 literal
entries through Nextest, 3,219 of 3,255 dynamic entries, 212 of 214 parent
calls, 123 of 123 outside calls, and 195 of 196 standalone calls. Separately,
both mapped compile-fail examples matched their passing doctest source lines.
Nine known differences and two of five upstream skips had passing regression
tests on Linux. These are not identical-behavior results. The complete
three-OS mapping still requires native Windows and macOS job evidence.

The ordinary optimized Linux executable from the exact 620e4313 tree used
Rust 1.101.0, `cargo build --locked --offline --release -j1`, and produced
SHA-256 `1471d3246e4469c9724e219135270f9ef03a91b4b5446ce6247bf53896c680cc`.
All 64 balanced loopback installations passed (eight rounds, four clients
or modes, cold and warm); all 32 warm runs had zero accepts and requests.
On pinned lowdb, three native offline runs matched all 819 entries and both
lockfiles. An additional three-way offline comparison passed nine measured
samples after warmups; only Bun's absent private npm lock was exempt.
These shared-host smoke runs establish correctness on these fixtures, not
an across-workload latency ranking.

A later complete Linux regression on the exact 2733a5df tree passed
6,075/6,075, zero skipped (+11 tests since df0dc842). All 646 test
binaries were present in the 71 disjoint batches. This full run is distinct
from the 247 affected tests that qualified its initial main update.

The [complete Linux test manifest for f7db9a84](tools/qualification-linux-f7db9a84.json)
records 6,087 passed tests in 647 test binaries (71 disjoint batches;
zero skips, 12 more cases and one more binary than 2733a5df).
This was not a first-attempt clean run. An `explore` redaction test found
its dummy value inside the temporary directory's name in a reported path.
A distinct dummy value was absent from both output streams. The same test
and its entire 58-case batch passed under a neutral temporary path.
The runner retained only 54 previously successful same-tree batches
(3,913 tests), after checking the binary targets, individual pass counts
and saved log and metadata digests, and ran all outstanding batches.
No assertion was changed or failed batch included in the result.

On the same revision, separate environment-enabled checks exercised four
full upstream Arborist graphs (371, 349, 472 and 143 entries including
roots), as well as 26 generated CycloneDX and 16 SPDX documents against
the pinned schemas with required-field negative controls. A zero-skip
summary alone does not establish that optional assertions were exercised.
These results do not qualify Windows, macOS or release filesystem probes.

On [b9fad802](https://github.com/mkusaka/modpkg/commit/b9fad8020bfc5353f2f5bd21de356115315453bdbc9dc70c23d7c8743ee9b9e8),
the ordinary local `npm pack` mode corpus improved from 5/10 to 10/10:
actual tarball bytes, member modes, exit status, stdout and stderr matched.
The targeted Rust tests passed 122/122 (zero skipped). The native path
comparison also matched 30 npm paths and both global prefix defaults.

The [opt-in locked project check](tools/locked-project-checks.py) compared
the same binary with npm 12.2.3 in separate installations. Eleventy
Navigation and Eleventy RSS passed their own 25 and 44 Node tests in both
clients; their 17- and 2,134-entry trees and both locks matched. Running the
installed, pinned Eleventy renderer produced four byte-identical RSS sample
files on the same unchanged source. This does not certify the authored
`run sample`: its unqualified npx request failed offline in both arms.
For Azure/cli, the unmodified `run build` rebuilt the deleted
`dist/index.js` via TypeScript/ncc in both installations, yielding 65,503
bytes, mode 0644, SHA-256
`a33346ab84f540093472103e73b1dd350650c734fd2bc8c0584025003a24ff10`;
all 550 installed entries and both locks matched. Its placeholder test was
not counted, and the generated Action was not executed. On pinned Octokit
auth-token.js, the two independent installations matched all 1,831 entries
and both locks; esbuild and TypeScript emitted the same 16 paths, modes
and bytes. The authored test ran its nested Prettier pretest and all 16
Vitest tests in both clients. In total, these four named projects supplied
85 genuine tests per client and two matching authored builds, not four
successful test scripts or a release-wide matrix.

The broad unmodified CLI comparator remains unqualified on this local
host. The pinned npm control could not enumerate interfaces with Node's
`os.networkInterfaces()`, so its own `local-address=127.0.0.1` fixture
failed before the native comparison. Do not report that check as passed;
the scoped results above are independent of it.

[Linux on 234a7a52](https://github.com/mkusaka/modpkg/actions/runs/52493646626)
matched all 261 tree and lock rows from 1246887d. Across 2,548,277 files,
326,645 directories and 5,984 symlinks there were 261 public locks and
256 hidden locks. Five hidden locks were absent for both clients.
[Windows and macOS](https://github.com/mkusaka/modpkg/actions/runs/52493646608)
matched nine rows each. [Workspace omission](https://github.com/mkusaka/modpkg/actions/runs/52493646642)
matched all 206 offline trees and both lock formats.
[The four projects](https://github.com/mkusaka/modpkg/actions/runs/52493646824)
passed with 27 lowdb tests, 128 checkout tests, 130 labeler tests and the
Homebridge lint, build and synthetic registration checks.

On 8f7ca02f, [one npm pack comparison](https://github.com/mkusaka/modpkg/actions/runs/52495254361/job/162403200036)
timed out despite a timer in the Node process. The next revision removed
the preload, reserved Nextest capacity for the test and bounded each npm
invocation on Linux runners with an external timeout.
[The f6d9ab05 matrix](https://github.com/mkusaka/modpkg/actions/runs/52500909293)
passed 5,997 Linux, 5,911 macOS and 5,684 Windows workspace tests.
The Linux pack notice comparison took 1.851 s and all 256 CLI comparisons
passed. The original cause of the intermittent stall is still unknown.

### Installation and archive checks on b8ac530d

The [Rust matrix](https://github.com/mkusaka/modpkg/actions/runs/52471575619)
passed 5,988 tests on Linux, 5,902 on macOS and 5,675 on Windows.
The [206 offline workspace cases](https://github.com/mkusaka/modpkg/actions/runs/52471575696)
matched npm 12.2.3 on complete trees and both locks. The
[Linux installation comparison](https://github.com/mkusaka/modpkg/actions/runs/52471575629)
retained all 261 results from a163ec9d, covering 2,548,277 files,
326,645 directories and 5,984 symlinks. All public locks and 256
hidden locks matched. Five production cases omitted the hidden lock on
both sides. [Windows and macOS](https://github.com/mkusaka/modpkg/actions/runs/52471575581)
each retained nine rows. All [four project checks](https://github.com/mkusaka/modpkg/actions/runs/52471575601)
passed, including the Homebridge template's synthetic registration.

The [archive checks](https://github.com/mkusaka/modpkg/actions/runs/52471575663)
distinguish reserved fixed symbols 286 and 287 at the beginning of the
first DEFLATE block from a truncated prefix. Both clients preserved the
input manifest and public lock. Other malformed streams still need
individual comparison. The nine documented differences and five upstream
skips remain separate from the passing upstream cases.

The four Linux shards kept the same 87 revisions. The longest comparison
took 367 seconds [before reordering](https://github.com/mkusaka/modpkg/actions/runs/52453333515),
372 seconds [on a163ec9d](https://github.com/mkusaka/modpkg/actions/runs/52464481809)
and 304 seconds on b8ac530d. Start times on b8ac530d differed by nine
minutes. Runner availability prevents a claim of faster end-to-end CI.

[Linux on 9491af3d](https://github.com/mkusaka/modpkg/actions/runs/52446824450)
retained all 261 tree and lock comparison rows from 1d648366.
[Linux Nextest](https://github.com/mkusaka/modpkg/actions/runs/52446824407/job/162242979487)
passed 5,975 tests and 255 CLI comparisons. The format job was separate.

The next omission patch on a82ed697 missed the new argument in the staged
archive comparison. The fix in 1e7488a7 passes no nested child for that
path. [The lifecycle job on a8010b60](https://github.com/mkusaka/modpkg/actions/runs/52451779554/job/162261396780)
passed the offline restore and omission test, parent and child archive
verification, and the original single-package drift checks. Partial
or cancelled CI runs are not counted as complete test matrices.

[Real project builds on 9491af3d](https://github.com/mkusaka/modpkg/actions/runs/52446824505)
passed lowdb, actions/checkout, actions/labeler and the Homebridge plugin
template. [Windows and macOS](https://github.com/mkusaka/modpkg/actions/runs/52446824409)
retained all nine comparison rows per platform from 1d648366.
[Windows Nextest](https://github.com/mkusaka/modpkg/actions/runs/52446824407/job/162242979385)
passed 5,665 workspace tests and 140 npm comparisons. The format check
flagged two expressions in partial.rs. Both changed in the omission patch.

[Linux on 1d648366](https://github.com/mkusaka/modpkg/actions/runs/52443813659)
retained all 261 results from 6042a63f, including all tree and lock
digests. [Windows and macOS](https://github.com/mkusaka/modpkg/actions/runs/52443813721)
each retained nine results. The [four real project checks on 6042a63f](https://github.com/mkusaka/modpkg/actions/runs/52442039584)
passed. The subsequent project run on 1d648366 was cancelled while
queued, so it contributes no new build evidence.

[Linux on 6042a63f](https://github.com/mkusaka/modpkg/actions/runs/52442039601)
matched all 261 rows from 67df3400, including 2,548,277 files, 326,645
directories, 5,984 symlinks, 261 public locks and 256 hidden locks.
Five cases lacked a hidden lock on both sides.
[Windows and macOS](https://github.com/mkusaka/modpkg/actions/runs/52442039663)
matched all nine rows per host. On Windows the jQuery ci comparison took
444.359 s for npm, 50.984 s for mod and 8.750 s for both snapshots.
The two project workers overlap. Per-client timings are not additive
across projects. [Rust on b2e5a01f](https://github.com/mkusaka/modpkg/actions/runs/52440480542)
passed all three test jobs and the mapped-test check.

[Workspace flags on 6042a63f](https://github.com/mkusaka/modpkg/actions/runs/52442039474/job/162227196896)
matched 206 complete offline trees and both locks.
[Command comparisons](https://github.com/mkusaka/modpkg/actions/runs/52442039574/job/162227197266)
matched usage and help for 68 commands, 56 aliases and 11 subcommands.
[Arborist tree replay](https://github.com/mkusaka/modpkg/actions/runs/52442039559)
also passed. [The OS jobs](https://github.com/mkusaka/modpkg/actions/runs/52442039529)
passed 5,970 workspace tests on Linux, 5,884 on macOS and 5,664 on
Windows. The separate Rust format check requested a line break in the
CLI shorthand condition and [passed on 1d648366](https://github.com/mkusaka/modpkg/actions/runs/52443813627/job/162233129981).

[Linux on b2e5a01f](https://github.com/mkusaka/modpkg/actions/runs/52440480542/job/162222020644)
passed 255 CLI comparisons. The pack notice test took 2.959 seconds.
[Reconciliation on 67df3400](https://github.com/mkusaka/modpkg/actions/runs/52438117978/job/162226756652)
confirmed 4,741 literal and 3,255 dynamic mappings across the three hosts.

[Linux on 67df3400](https://github.com/mkusaka/modpkg/actions/runs/52438117978/job/162214140453)
passed 5,965 workspace tests and 255 CLI comparisons. The pack notice
comparison passed in 3.127 seconds with the same test code as a8aed9f0,
before the diagnostic changes. The earlier timeout remains unexplained.
The init manifest, preview, workspace links and both locks matched again.
[macOS](https://github.com/mkusaka/modpkg/actions/runs/52438117978/job/162214140075)
passed 5,879 workspace tests and 146 npm comparisons.
[Windows](https://github.com/mkusaka/modpkg/actions/runs/52438117978/job/162214140516)
passed 5,660 workspace tests, 20 lease stress iterations and 140 npm
comparisons. [Release profiling](https://github.com/mkusaka/modpkg/actions/runs/52438117841)
completed on all three hosts.

[The a8aed9f0 matrix](https://github.com/mkusaka/modpkg/actions/runs/52435917689)
passed 5,965 workspace tests on Linux, 5,879 on macOS and 5,660 on
Windows. The [Linux npm comparison](https://github.com/mkusaka/modpkg/actions/runs/52435917689/job/162206841629)
confirmed init output with the array fixture, but a separate pack notice
comparison timed out at 300 seconds. Its native-only pass succeeded.
The timeout log did not identify the pending child. The test now records
each invocation separately and disables npm update checks in its isolated
environment. The timeout and notice assertions are unchanged.

[Rust on a9f067cd](https://github.com/mkusaka/modpkg/actions/runs/52432429546)
passed 5,963 workspace tests on Linux, 5,877 on macOS and 5,658 on
Windows. The [Linux comparison](https://github.com/mkusaka/modpkg/actions/runs/52432429546/job/162195051560)
confirmed the init manifest and preview, workspace links and both locks.
[Cross-platform reconciliation](https://github.com/mkusaka/modpkg/actions/runs/52432429546/job/162210144521)
confirmed 4,741 literal and 3,255 dynamic mappings. The nine known
differences and five skipped upstream cases remain separate.

[Linux on a9f067cd](https://github.com/mkusaka/modpkg/actions/runs/52432429570)
retained all 261 results from b1fdda27, including every tree and both
lock digests. [Windows and macOS](https://github.com/mkusaka/modpkg/actions/runs/52432429545)
each matched nine installations. [All four pinned builds](https://github.com/mkusaka/modpkg/actions/runs/52432429479)
and the [Arborist upstream tree replay](https://github.com/mkusaka/modpkg/actions/runs/52432429607)
passed on the same commit.

[Linux on 66165f02](https://github.com/mkusaka/modpkg/actions/runs/52429315317)
matched all 261 installation results from b1fdda27. The
[Windows and macOS checks](https://github.com/mkusaka/modpkg/actions/runs/52429315332)
matched all nine comparisons per host. [SemVer on a9f067cd](https://github.com/mkusaka/modpkg/actions/runs/52432429546/job/162195050943)
matched all 74,176 cases, including 320 right-to-left conversions.

[CLI comparison on 4c33a73e](https://github.com/mkusaka/modpkg/actions/runs/52428047770/job/162180362864)
found the correct first legacy repository at the wrong position in the
init manifest. The fix on a9f067cd reserves the repository field between
scripts and keywords. The original manifest and preview byte checks remain.

[Linux on fd3f4cee](https://github.com/mkusaka/modpkg/actions/runs/52424630219/job/162168922006)
passed 5,956 workspace tests and [Windows](https://github.com/mkusaka/modpkg/actions/runs/52424630219/job/162168922293)
passed 5,651. [macOS](https://github.com/mkusaka/modpkg/actions/runs/52424630219/job/162168922435)
passed 5,870. [The combined report](https://github.com/mkusaka/modpkg/actions/runs/52424630219/job/162192722297)
confirmed 4,741 literal and 3,255 dynamic entries and separately tracked
nine known differences. The [SemVer check on 4c33a73e](https://github.com/mkusaka/modpkg/actions/runs/52428047770/job/162180362979)
matched 512 forward coerce, 28,800 subset and 44,544 validRange cases.
Right-to-left extraction is a separate matrix introduced on 66165f02.

[Linux on b1fdda27](https://github.com/mkusaka/modpkg/actions/runs/52418924137/job/162149579117)
passed 5,951 workspace tests and
[Windows](https://github.com/mkusaka/modpkg/actions/runs/52418924137/job/162149579497)
passed 5,646. [macOS](https://github.com/mkusaka/modpkg/actions/runs/52418924137/job/162149578578)
passed 5,865 workspace tests and a separate 146 CLI checks. All three
included the replacement file URL tests. [Cross-platform reconciliation](https://github.com/mkusaka/modpkg/actions/runs/52418924137/job/162178319393)
confirmed 4,741 literal and 3,255 dynamic entries against Nextest.
The nine difference regressions and five upstream skips remain separate.
Windows
also passed the failed final write, cache repair, independent aliases
and nested restart cases. [Linux release instrumentation](https://github.com/mkusaka/modpkg/actions/runs/52418924206/job/162149579327)
counted 33 direct writer calls and 3 buffered calls for 131,073 bytes
delivered in 4 KiB chunks. These are calls to a test writer.
[The Linux filesystem job](https://github.com/mkusaka/modpkg/actions/runs/52418924179/job/162151547524)
passed the masked nested plan and stale lock controls.

[Arborist on 1e1418cd](https://github.com/mkusaka/modpkg/actions/runs/52417682457/job/162145355426)
passed the legacy workspace self-reference and relative component tests.
[Linux on 293cdfe4](https://github.com/mkusaka/modpkg/actions/runs/52414320131/job/162133873579)
observed 34 getdents64 calls across 17 directories in the flat control.
The nested graph and the graph with an additional unresolved request each
made zero directory reads during partial-plan preparation. Both still
require full staging. The probe excludes staging and publication.

[The combined mapping check on ce944c19](https://github.com/mkusaka/modpkg/actions/runs/52410682257/job/162133106462)
matched 4,741 literal and 3,255 dynamic cases to passing Nextest tests.
It also matched 214 parent calls, 123 outside calls and 196 standalone
calls. The nine known differences and five upstream skips have separate
regressions and remain outside the compatibility count.

[Linux on 2d097bbf](https://github.com/mkusaka/modpkg/actions/runs/52412794837/job/162128750329)
passed 5,944 of 5,945 workspace tests. The failing file URL test used an
empty base as a substitute for a failed URL constructor. npm uses the
current directory for that input. The follow-up on 99e55762 separates
the valid empty base from the injected error in test/basic.js:799.
[The dedicated Linux job](https://github.com/mkusaka/modpkg/actions/runs/52416009004/job/162142874316)
passed the injected failure, empty base and original directory spelling
tests on 99e55762.

[Same-revision Rust jobs on ce944c19](https://github.com/mkusaka/modpkg/actions/runs/52410682257)
passed all workspace tests on [Linux](https://github.com/mkusaka/modpkg/actions/runs/52410682257/job/162121693251)
(5,943), [macOS](https://github.com/mkusaka/modpkg/actions/runs/52410682257/job/162121692949)
(5,857) and [Windows](https://github.com/mkusaka/modpkg/actions/runs/52410682257/job/162121693297)
(5,637). Windows also passed the 20 lease stress iterations. On Linux,
the run notice test passed both independently and against npm 12.2.3.
[Platform comparisons](https://github.com/mkusaka/modpkg/actions/runs/52410682339)
passed nine real installations each on macOS and Windows.
[Linux replay on 2d097bbf](https://github.com/mkusaka/modpkg/actions/runs/52412794784/job/162128748735)
passed direct local owner ordering for both lock projections.
[All 261 Linux comparisons](https://github.com/mkusaka/modpkg/actions/runs/52412796248)
produced exactly the same result rows as ce944c19. The four intervals
were 331, 280, 160 and 328 seconds.

The legacy link regression passed in three separate Rust jobs.
[Linux on e33c7e3b](https://github.com/mkusaka/modpkg/actions/runs/52409060039/job/162116251721)
passed 5,924 workspace tests,
[macOS on 116ebbd3](https://github.com/mkusaka/modpkg/actions/runs/52408547251/job/162114563106)
passed 5,796 and
[Windows on 011f0226](https://github.com/mkusaka/modpkg/actions/runs/52408621930/job/162114816758)
passed 5,606.
[Platform comparisons on 9421f17c](https://github.com/mkusaka/modpkg/actions/runs/52407657274)
matched all nine installations per OS on macOS and Windows.
[Arborist on ce944c19](https://github.com/mkusaka/modpkg/actions/runs/52410682251/job/162121693309)
passed the shared alias tests for workspace path ordering and root precedence.
[Git URL tests](https://github.com/mkusaka/modpkg/actions/runs/52410682262/job/162121692723)
passed the drive, port and backslash cases on that revision.

[Linux on 116ebbd3](https://github.com/mkusaka/modpkg/actions/runs/52408547257/job/162114562427)
passed the hidden cache tests for dangling links with an unrelated extra
record, changed scope and parent timestamps, and invalid provenance.
PERF-015 now compares the previous three membership probes per package
with a single lookup on a complete, flat inventory. Run
`target/release/examples/inventory-alloc --hidden` and pass its JSON lines
to `python3 tools/check-perf-probes.py hidden REPORT`. The two variants
share the same 1,000 packages and alternate execution order in eight
pairs of 32 passes each. These timings exclude parsing, metadata and I/O.
The surrounding validation checks every package and rejects a stale
cache. A development build provides a separate functional check.

[Legacy link and archive replay on 9421f17c](https://github.com/mkusaka/modpkg/actions/runs/52407657299)
passed the alias migration that failed on 37a7d993. The pinned npm CLI
omitted a redundant alias target name and kept a name that differed from
the folder. Plain and compressed old PAX records also matched, including
ignored type and mode fields. [All four project builds and test suites](https://github.com/mkusaka/modpkg/actions/runs/52407657239)
and the [workspace comparison](https://github.com/mkusaka/modpkg/actions/runs/52407657398)
passed on that revision.

[The standalone semver job on 37a7d993](https://github.com/mkusaka/modpkg/actions/runs/52405832678/job/162105419356)
matched all 28,800 subset and 44,544 validRange cases at node-semver
10745038. [Archive replay](https://github.com/mkusaka/modpkg/actions/runs/52405832631)
also matched the legacy PAX path override, including a literal equals
sign, ignore-file renaming and the following ordinary file.
[Replay on 47d793a2](https://github.com/mkusaka/modpkg/actions/runs/52406605763)
matched old PAX sizes equal to the physical size. Rust tests rejected
contradictory sizes before writing. Link overrides remain unsupported.

[Linux on 37a7d993](https://github.com/mkusaka/modpkg/actions/runs/52405832678/job/162105420094)
passed 5,841 of 5,842 tests. The sole failure expected a redundant target
name for an alias migrated from a v1 lock. npm 11.21.3 omitted the name
when the folder matched the manifest, and retained a different name.
The legacy_links test now compares both cases with npm 12.2.3 in CI.
The same Linux job passed the separate 246 and 88 test CLI comparison
groups, including script color and workspace listing checks.

[Windows and macOS replay on a446fa2f](https://github.com/mkusaka/modpkg/actions/runs/52403069412)
matched lowdb, actions/checkout and jquery across three installation
modes on each OS. Each platform matched nine public locks and seven
hidden locks. Two hidden locks were absent on both sides per platform.

[Archive replay on fbc1adf8](https://github.com/mkusaka/modpkg/actions/runs/52405108232/job/162103000196)
matched the pinned npm diagnostics and unchanged public locks for eight
truncated tar inputs. This includes complete files missing some or all
of the final block padding, in both plain and gzip streams.
[Real project verification on bf680184](https://github.com/mkusaka/modpkg/actions/runs/52404794154)
passed checkout, labeler, homebridge-plugin-template and lowdb.

The linked installer still differs when an omitted local owner has a
required local child. A disposable npm 11.21.3 probe replaced an existing
child directory and its contents under that owner. Preserve existing files
until that path has explicit publication and rollback handling. The local
probe does not establish pinned npm behavior on every platform.

[The four Linux shards on a446fa2f](https://github.com/mkusaka/modpkg/actions/runs/52403069409)
matched all 261 installations across 87 projects. All public locks matched,
256 hidden locks matched and five were absent on both sides. The compared
trees contained 2,548,277 files, 326,645 directories and 5,984 symlinks.
[Archive checks on 60a21d29](https://github.com/mkusaka/modpkg/actions/runs/52404456266)
matched the pinned npm rejection and unchanged public lock for bad USTAR
checksums, partial first headers and nameless entries in plain and gzip
streams, plus gzip containing non-tar data. Its
[workspace checks](https://github.com/mkusaka/modpkg/actions/runs/52404456316)
also passed. The Rust matrix on that revision was superseded before testing.

[Real builds and tests on 6d384a80](https://github.com/mkusaka/modpkg/actions/runs/52405331526)
and [archive and lifecycle comparisons](https://github.com/mkusaka/modpkg/actions/runs/52405331403)
passed. The Rust matrix was cancelled. A local stable Linux run on that
revision passed Clippy and all 1,241 library cases outside Arborist and CLI.

A Linux Ohm run passed 27 focused tests covering bundled local copies,
directory aliases, malformed query attributes, lifecycle configuration and
dangling global links. Across 26 local dependency comparisons the manifest
and both lockfiles matched npm byte for byte. On rejection by
`ci --allow-file=none`, npm removes a previous installation while mod
restores it. The rejection fixture starts with only a public lock and does
not establish parity for this failure after a prior install.
A further 53 focused Ohm tests passed for file policies, scoped global
repairs, global query roots and pacote remote tarball requests.

The first Linux stable shard on e33c7e3b passed all 1,251 library
cases outside the CLI and Arborist. The [lifecycle and archive check](https://github.com/mkusaka/modpkg/actions/runs/52409060017)
and [Arborist tree replay](https://github.com/mkusaka/modpkg/actions/runs/52409060110)
passed on that revision. A later pair of Ohm runs passed 112 tests
including workspace tarballs, mixed global repairs and outdated queries.
The launcher version and a templated user agent produced matching
headers for info, ping and search against npm 12.2.3. Ordinary and
scoped view also matched the default user agent with Node v24.24.0.
Native invocation without a launcher still lacks the default runtime
identity for these reads.

On the Linux working tree based on 011f0226, stable formatting and
workspace Clippy passed with warnings denied. The first version of the
unversioned directory copy test failed on ci. After limiting the version
exception to matching direct file requests, all 31 focused Ohm tests
passed. Eight pinned install and ci comparisons for unversioned folders
and tarballs matched the manifests, both locks and installed payloads.
The local HTTP comparison matched all six selected headers for info,
ping and search with a fixed user agent. In particular, only package
metadata requests received pacote identifiers and search sent */*.

On 6d384a80, Linux stable passed 5,838 of 5,839 Nextest cases and all
13 doctests. The lone failure expected a redundant target name in a
replayed v1 alias. Running npm 12.2.3 and mod with a fresh project and
v1, v2 and v3 seeds confirmed both public and hidden targets contain the
name only on fresh creation. With just the regression test corrected to
compare both complete entries, all 243 cases in the affected shard passed.
The combined results cover 4,736 of 4,743 mapped literals plus two
compile-fail doctests, 3,219 of 3,255 dynamic inputs and nine known
difference regressions. Windows cases remain outside this Linux run.
These totals do not verify later production changes.

Two subsequent Ohm runs passed 131 focused cases including scoped and
dangling global links, directory binaries, alias replay and query paths.
With an explicit user agent, ordinary and scoped view requests matched
the six checked headers including npm-command. Search still requested
application/json where npm sent */*.

The Linux stable CLI run on 6d384a80 passed all 3,106 Nextest cases with
no skips. The [four project builds and tests](https://github.com/mkusaka/modpkg/actions/runs/52406444784)
and [archive and workspace checks](https://github.com/mkusaka/modpkg/actions/runs/52406444808)
on 4994bdc5 passed. The Rust matrix on that revision was cancelled.

A later Linux Ohm run passed 112 tests across registry fetch, pacote,
installation policy, global prefix inspection and scoped updates. The
pinned npm source policy comparison matched nine rejection cases.
Requests for ordinary and scoped packages in a local view fixture now
match npm's package identity, request type, pacote version and Accept.
User-Agent and npm-command still differed in that run. Restricted source
errors omit private URLs even when npm prints the original request.

The Linux stable rerun at a1b53d1d passed 3,044 of 3,047 CLI cases.
The three failures concerned forced colors in package and workspace
listings. All three then passed in a 47-case Linux Ohm run with the
listing correction from 60a21d29. The Git subdirectory test also
passed after integrating a446fa2f. These targeted reruns are separate
from the complete stable run.

Direct native install and ci now resolve the default user agent on
demand when executing hooks. Six comparisons against npm 12.2.3 matched
preinstall, install, postinstall and prepare output with the default,
a custom template and ignored scripts. A Unix recording executable
confirmed zero Node version probes on a project with no hooks.
Twenty local alias comparisons also matched manifest and lock bytes,
including peer and optional saves and an install following ci.

[Linux archive checks on a446fa2f](https://github.com/mkusaka/modpkg/actions/runs/52403069420/job/162096839466)
passed the Git subdirectory test that failed on cdcef732. The fetcher
rejects ambiguous raw subdirectory attributes before using the shorter
path returned by npm-package-arg. The same job passed 21 remote tests,
including V7 with and without a supplied integrity pin. Offline ci
matched npm's error code, summary, detail and unchanged public lock for
two truncated member lengths in both plain and gzip-compressed tar.
[The earlier Linux job](https://github.com/mkusaka/modpkg/actions/runs/52400976921/job/162089076510)
matched eight local directory installations and replays, including
optional and development omissions. That job had one Nextest failure
in 5,720 cases, the Git case above.

Fourteen Linux comparisons against npm 12.2.3 matched local alias
installations and clean replays. The checks include named and unnamed
local manifests, scoped archive aliases, directory copies, symlinks and
a frozen switch between link and copy. Manifest and public and hidden
lock bytes were compared, including inferred names. The public lock
remains unchanged when the installation mode changes during ci.

[The macOS run on a1b53d1d](https://github.com/mkusaka/modpkg/actions/runs/52401801683/job/162091871278)
exposed three failures in forced-color script listings, a Git subdirectory
case and an npm oracle request missing from a global outdated fixture.
Listing now reads terminal color policy independently of script execution.
The Git fetch boundary on a446fa2f rejects ambiguous paths even when
npm-package-arg truncates them. The earlier Linux library rerun on
a1b53d1d passed 1,234 of 1,235 tests with that Git case failing.

[The workspace and archive job on a1b53d1d](https://github.com/mkusaka/modpkg/actions/runs/52401801754)
passed, as did [the Arborist replay](https://github.com/mkusaka/modpkg/actions/runs/52401801795)
and [workspace flags](https://github.com/mkusaka/modpkg/actions/runs/52401801728).
The earlier Linux stable run passed 1,481 Arborist tests across six shards
and 13 doctests. Its CLI run passed 2,994 of 2,995 cases. The sole failure
was the obsolete install strategy assertion corrected in cdcef732.
The rerun on a1b53d1d passed formatting and workspace Clippy with warnings
denied. Report any subsequent suite results against their own revision.

The Rust CI detector agreed with the pinned ci-info 4.4.0 module for
all 53 bundled providers and six additional environment combinations.
The native executable matched npm user agents in ten workspace cases
without a launcher and in 16 explicit template cases across run, exec,
install and ci, including empty values. No npm process supplies these runtime values to mod.

[Full installation comparison on 8fbf4e0d](https://github.com/mkusaka/modpkg/actions/runs/52397054352)
matched 87 pinned projects in each of three modes (`ci`, `install` and
`ci --omit=dev`). All 261 public lockfiles matched. The hidden lock matched
in 256 comparisons and was absent on both sides in five. Tree comparison
covered 2,548,277 files, 326,645 directories and 5,984 symlinks.
[Four builds and test suites](https://github.com/mkusaka/modpkg/actions/runs/52397054286)
passed on that revision, covering actions/checkout, actions/labeler,
homebridge/homebridge-plugin-template and typicode/lowdb.

In a separate Linux comparison against npm 12.2.3, all ten child user
agents matched for `exec` and `run` through the launcher environment.
The five modes were root, one selected member, all members, implicit
selection from a member and disabled workspaces from a member.
Twenty-seven install preference cases and eight missing or empty
numeric option cases also matched. Replaying six install and ci calls
confirmed that an unknown install strategy issues two warnings and
succeeds without changing the lockfile. The corrected assertion passed
in isolation. These results do not establish full CLI parity.

[Linux on db1624f2](https://github.com/mkusaka/modpkg/actions/runs/52395082775/job/162069116355)
passed 5,650 Nextest cases and 220 oracle comparisons. Compared with
04e54572 (job 162053826243),
the compatibility step took about 158 s versus 277 s with two config
workers and the example builds took 0.07 s versus 18.39 s with shared
workspace features. Runner speeds also differed. These observations
do not establish a package manager performance improvement. macOS
and Windows had separate test failures. The subsequent
[Arborist replay](https://github.com/mkusaka/modpkg/actions/runs/52396470064/job/162073805226)
passed 106 cases including legacy peer omission in linked installs.

On Linux the install preference and private subtree changes passed
workspace Clippy with warnings denied and all 1,227 library Nextest cases
before integration with a8259bbd. The full CLI and Arborist runs remain
separate gates. Twenty install switch and dependency selector comparisons
matched npm, including the lifecycle environment. Six force probes matched
the first warning line after command branding, including ANSI styling.

For PERF-009, three alternating Linux Ohm trials on an npm-installed
global prefix reduced manifest opens for each of the owner and its
private child from five to four in previews and six to five on writes.
The unchanged control stayed at four and five. Reports and prefix
snapshots matched npm. See [the measurement procedure](tools/optimization-bench.md).
This result concerns open counts only.

[Workspace checks on 9802b809](https://github.com/mkusaka/modpkg/actions/runs/52396470076/job/162073804418)
passed 210 Rust tests and matched 206 offline trees including public
and hidden locks. [Command checks](https://github.com/mkusaka/modpkg/actions/runs/52396470050/job/162074894925)
passed the local and named link suite, including retry after a local
command collision with one or two missing registry requests. These
results describe individual steps, not the entire command workflow.

The Linux integration build before the offline metadata merge passed
1,086 selected stable Nextest cases with no skips, 13 doctests, and
workspace Clippy with warnings denied. This included the two updated
exit-handler tests and all selected listing and global update cases.

Linux stable Nextest ran 5,636 tests on the frozen-input integration
build. All 1,225 library and 1,480 Arborist cases passed. The CLI
passed 2,929 of 2,931. The two outdated empty-directory assertions
described below passed on rerun after correction. All 13 doctests
passed. These are separate runs, not a green full-suite result.

A subsequent Ohm build passed all 139 ls snapshots, including the
combined invalid and extraneous label regression. The same source
passed stable workspace Clippy with warnings denied. The offline
usage job now exercises exec with a PTY, piped commands, workspace
selection, package-only invocation, forced colors, CI and metadata
misses. All 11 Linux comparisons passed locally. The comparison
normalizes the log producer name and preserves the child output.

[Full Linux comparison on d5076d81](https://github.com/mkusaka/modpkg/actions/runs/52389394470)
passed 261 installations of 87 projects across four shards. All
2,880,906 entries and 261 public locks matched. The hidden lock matched
in 256 installations and was absent from both trees in the remaining five.

[Platform comparison on 04e54572](https://github.com/mkusaka/modpkg/actions/runs/52390592788)
matched nine installations per host, with 82,974 Windows entries and
82,572 macOS entries. Seven installations on each host had hidden locks.
[Windows Rust](https://github.com/mkusaka/modpkg/actions/runs/52390592726/job/162053825907)
passed 5,296 Nextest cases, 20 stress iterations and 97 oracle tests.
[Linux Rust](https://github.com/mkusaka/modpkg/actions/runs/52390592726/job/162053826243)
passed 5,581 Nextest cases, followed by 209 tests with the pinned CLI.
The macOS Rust job was cancelled.

Linux stable Nextest passed 669 selected cases on 7c84e21 (231 filtered
out). Its [workspace flag](https://github.com/mkusaka/modpkg/actions/runs/52392201744)
and [Arborist replay](https://github.com/mkusaka/modpkg/actions/runs/52392201819)
jobs passed. Other cancelled checks do not count as passes.

A subsequent Linux Ohm build matched npm 12.2.3 on 26 frozen input
comparisons, including malformed and stale locks, unversioned local
dependencies and absent project manifests. Four more lock-only ci and
install-ci-test runs matched lifecycle behavior and hidden lock bytes.
An empty directory reports EUSAGE, while a valid unversioned lock without
a manifest reports ENOENT. The stable suite caught two obsolete ENOENT
expectations for the empty directory, which were checked against npm.

Piped input to argument-free exec matched npm's output and status 17
for the default command, a separator, an explicit shell, a workspace and
an empty call. The terminal comparison matched the default prompt and
the CI warning. Later comparisons also matched workspace prompts, forced colors
and six offline ENOTCACHED responses. The integrated command keeps the
metadata preflight before installation consent. Warm-cache execution
without installation consent still needs separate verification.

[Nested restarts on a5e4a29d](https://github.com/mkusaka/modpkg/actions/runs/52392263881/job/162059521846)
matched npm 12.2.3 on hook order, start-only suppression and forwarding
arguments after a nested separator. This comparison checks the executable
used by npm inside the hooks. It does not cover arbitrary nested options.

The Linux Git-dependent corpus shard starts Socket.IO early when using
multiple workers. All 66 comparisons and 798,322 entries matched in
[the scheduled run](https://github.com/mkusaka/modpkg/actions/runs/52389394470/job/162055939330)
and [the earlier run](https://github.com/mkusaka/modpkg/actions/runs/52386628466/job/162042459220).
The interval from the first ci comparison through the last production
summary fell from about 459 to 278 seconds. These are individual hosted
runs with variable network and runner load. Serial order is unchanged.

[Arborist on 04e54572](https://github.com/mkusaka/modpkg/actions/runs/52390592815/job/162053825686)
passed 105 tests. The added suites cover optional workspace providers,
the omitted intermediate in a dependency cycle, repeated external
installs and rechecking directory grants on each invocation.
[Archive and lifecycle checks](https://github.com/mkusaka/modpkg/actions/runs/52390592719/job/162053824974)
passed 55 Rust tests, 19 malformed archive comparisons and the two
compression detection fixtures with both ignore-file collision orders.
Those fixtures checked installed paths, contents and locks. [Linux on dbac5aa7](https://github.com/mkusaka/modpkg/actions/runs/52394188021/job/162066076314)
passed 55 Rust tests and matched npm 12.2.3 TAR_ENTRY_ERROR warnings
for final paths and ordering on both compressed and plain archives.
The silent and error log level suppression checks also passed. Diagnostics from npm's
private cache staging paths are outside that comparison.
[The workspace suite at this revision](https://github.com/mkusaka/modpkg/actions/runs/52390592707/job/162054576747)
also matched all 206 offline installations and four nested init cases.

[Workspace comparison on d5076d81](https://github.com/mkusaka/modpkg/actions/runs/52389394652/job/162050348315)
matched four explicit and implicit nested init cases and 206 offline
installs. [macOS](https://github.com/mkusaka/modpkg/actions/runs/52389394525/job/162049824804)
matched 82,572 entries over nine installs. The Windows comparison was
cancelled.

A Linux Ohm check and build of 986f886 passed the linked installation
comparison with npm 12.2.3. All nine strategy transitions, four optional
workspace combinations and eight external consumer snapshots matched.
The populated sibling cases differ outside the consumer. The earlier
comparison used the initial snapshot for both runs, so the second
observation did not establish a second removal. The revised probe compares
each invocation against its own starting state. It checks matching and
mismatched versions plus an unrelated locally edited package and requires
mod to preserve the external tree.

The next integration build passed 1,003 Linux stable Nextest cases with
no skips, including all tests in the selected ci, run, global update,
workspace, listing and query suites. Later changes to offline diagnostics,
workspace links and selector parsing passed 37 focused Linux Ohm tests
and 29 query tests, then another 35 CLI tests for exec selection, shared
invalid packages and type selectors. Stable workspace Clippy passed with
warnings denied after integration with 04e5457.

The offline comparison checks both cold ENOTCACHED and warm Missing or
Invalid diagnostics without making registry requests during offline use.
An exec probe compared the working directory, local prefix and argument
vector. Workspace options after the executable select targets up to the
first separator, which keeps subsequent options in the child arguments.
The unknown workspace diagnostic now repeats the log prefix on the
selector line. The additional comparison checks single, missing and
multiple operands and retains a single JSON summary.

[Linux on bcfa5f32](https://github.com/mkusaka/modpkg/actions/runs/52386628466)
matched 87 projects in each of three modes against npm 12.2.3. All
2,880,906 entries, 261 public locks and 256 hidden locks matched. Five
production installs had no hidden lock with either CLI. The per-project
records also matched [fb0f1f28](https://github.com/mkusaka/modpkg/actions/runs/52380620074).
[macOS on bcfa5f32](https://github.com/mkusaka/modpkg/actions/runs/52386628071/job/162040404044)
matched nine installs and 82,572 entries. Windows was cancelled.

[Workspace checks on 6966687c](https://github.com/mkusaka/modpkg/actions/runs/52387671153)
matched the two nested explicit init cases and 206 offline installations.
[Archive checks on 5bcfe79a](https://github.com/mkusaka/modpkg/actions/runs/52388417460/job/162046474632)
matched 12 USTAR, GNU and PAX comparisons across two umasks with plain
and gzip input. The 19 malformed samples returned matching exit codes
and preserved public locks. The [Arborist replay](https://github.com/mkusaka/modpkg/actions/runs/52388417329/job/162046474395)
passed 80 tests. That run excluded the standalone isolated key and sibling
suites, now selected separately in the same job.

The [command job on ab9aceb](https://github.com/mkusaka/modpkg/actions/runs/52388247160/job/162045945078)
failed an assertion about the working directory of a prefixed executable.
The pinned CLI runs scripts under the project and exec commands under
the invoking directory. Both preserve INIT_CWD and select the project
metadata. Without a separator npm rejects simultaneous global and
workspace options. The revised local Linux run passed all 765 tests
from the same command suites before integrating d5076d8.
The local inspection and global update run passed 522 selected tests,
with eight focused reruns after narrowing the command-name substitutions
in an error fixture. These checks do not replace the cross-platform jobs.

[The Linux comparison on 34de779](https://github.com/mkusaka/modpkg/actions/runs/52383151725)
passed all four shards. The twelve shard and mode summaries total 2,880,906
entries across 261 installs of 87 projects. There were 256 identical hidden
locks and five matching absences. This run predates the development-parent
optimization and the latest changes to inspection and global updates.

The [Windows job on 1fbbc1b](https://github.com/mkusaka/modpkg/actions/runs/52387011318/job/162041722185)
exposed three scoped path assertions that used a slash inside the package
name. Expected change records now join every path component using native
separators. The same job reported the multiline listing and leading
boolean regressions. The updated boolean test passed in a 449-test Linux
run. Windows confirmation remains pending.

npm 12.2.3 produced both orders of two changed dependencies in a global
update with a newer hoisted version. The test accepts only the two exact
npm reports for those complete and missing-sibling fixtures. Both native
preview and write must follow the same fixed order. All other fixtures
retain exact report comparisons.

[All four pinned projects on bcfa5f3](https://github.com/mkusaka/modpkg/actions/runs/52386628205)
passed. [The checkout job](https://github.com/mkusaka/modpkg/actions/runs/52386628205/job/162042175753)
matched 16,734 installed entries, 128 named Jest assertions in ten suites,
54 temporary entries after pairing and 269 other post-test entries.
This resolves the earlier randomly named configuration discrepancy on
that revision. The CLI changes below still require their own CI run.

Local Ohm builds passed 63 focused tests for numeric inspection,
workspace prefixes and scoped global owners, then 26 for exec and
transitive repairs. A separate comparison with npm 12.2.3 matched
27 lifecycle selection checks and 13 workspace command cases.

[Archive and workspace checks on 35214d94](https://github.com/mkusaka/modpkg/actions/runs/52382869570/job/162027611811)
passed the 19 malformed input comparisons against npm 12.2.3. The
three added cases distinguish excess dynamic symbol counts (exit 253)
from a truncated header (251) with the same public lock bytes as before
the failure. The two new decoder tests also passed with small buffers.
[macOS on that revision](https://github.com/mkusaka/modpkg/actions/runs/52382869749/job/162027613288)
matched nine pinned installs across 82,572 entries. The Windows job was
cancelled. This is separate from the full Rust test matrix.

The external linked comparison now distinguishes the consumer from its
sibling project. Local npm 11.21.3 preserved dependency declarations
without fetching them but removed an existing package in the sibling's
node_modules. The native regression requires that package to remain
intact. The pinned comparison reports changes in the disposable npm
sibling separately. Full equivalence for populated external sources is
open. The bin upgrade tests cover Node launchers with and without known
switches. Unknown arguments and partially edited files must remain intact.

The checkout test fixture embeds an absolute include.path in its temporary
.gitconfig. The comparison requires a single reference to a newly created
regular configuration file in the same test directory. It compares that
file's contents and permissions together with the rest of .gitconfig.
[Checkout on bcfa5f32](https://github.com/mkusaka/modpkg/actions/runs/52386628205/job/162042175753)
passed 128 assertions across ten Jest suites and compared 54 temporary
entries. The comparison preserves references between files while allowing
each runner to generate its own temporary names.

A Linux stable run on the local integration snapshot before the d9357bf
rebase passed 5,466 Nextest cases with zero skips (1,215 library, 2,784
CLI and 1,467 Arborist) and 13 doctests. The pinned npm 12.2.3 oracle was
enabled. The eight disjoint logs matched 4,736 of 4,743 literal mappings
and 3,219 of 3,255 dynamic inputs. Two more literal targets passed as
compile-fail doctests. Five literal and 36 dynamic entries still need
platform evidence outside Linux. All nine difference regressions passed,
which confirms the recorded deviations. It does not close those gaps.

Subsequent local Ohm builds passed 54 focused tests for global updates,
workspace parent order and CLI options, then 27 for scoped offers, query
values and workspace resets. All 18 lifecycle selection comparisons matched
the pinned client. The full Linux results above predate these changes.

Local Linux checks covered numeric dependency ordering, linked nodes,
scoped global updates and listing diagnostics. The development builds
passed 15 Node and reify-link tests and 14 focused CLI checks. Stable
workspace Clippy passed with warnings denied after integration.
The inventory check now rejects unreviewed literal registrations. Removing
the review for help.js line 156 in a temporary copy reproduced the failure.
All ten result-parser tests passed, including the local shard mode.
A complete pinned replay on this revision is still pending.

The [Linux comparison on fb0f1f28](https://github.com/mkusaka/modpkg/actions/runs/52380620074)
matched 261 installations across 87 projects and 2,880,906 entries,
including all public locks. There were 256 identical hidden locks and
five matching absences. [Workspace lifecycle tests on the same commit](https://github.com/mkusaka/modpkg/actions/runs/52380619876/job/162019897751)
passed both strict local review regressions. These runs predate the
change to the ordering of optional failures and omission. The expanded
offline comparison now exercises 96 shared-cycle cases on top of the
110 workspace checks. It also checks that ci preserves the public lock
with either traversal order. The [Linux replay on 682fce77](https://github.com/mkusaka/modpkg/actions/runs/52385380278/job/162036455889)
matched npm 12.2.3 on all 206 complete offline trees and both locks.

The [second checkout comparison](https://github.com/mkusaka/modpkg/actions/runs/52381165927/job/162026961847)
matched all 128 assertions and 48 temporary files. It still failed on
12 paths from three temporary home directories and their .gitconfig
files across both checkouts. The comparison now groups those new
directories with their regular configuration files and compares the
modes and file bytes. Unexpected children retain their literal paths.
The lowdb check also requires all 27 named tests, zero skips and
matching post-test project files. Both changes await a fresh CI run.

On [34de779](https://github.com/mkusaka/modpkg/commit/34de77939a720efd8ae6025e0c99ff0020f6614a16f451c424c35e426591b220),
Linux stable Clippy passed with warnings denied and 71 selected Nextest
cases passed after integrating concurrent changes. The earlier selection
passed 360 cases before the rebase. The selections overlap.

The upstream CI job now produces its summary and detailed reports in
one pass over the pinned sources. The pending, outside-call and suite
reports matched the independent commands byte for byte (14, 50 and 38
records respectively). The 14 pending registrations include nine
behavior differences and five explicit skips. No mapping credit changed.
The [dependency flag comparison](https://github.com/mkusaka/modpkg/actions/runs/52381805466)
also passed in CI on e5727ee.

The [checkout test comparison on 7c9b42b](https://github.com/mkusaka/modpkg/actions/runs/52379842850/job/162018044313)
matched all 128 named Jest assertions in ten suites. Its post-test file
comparison failed with 108 differences. Checkout creates UUID filenames
under the Git authentication fixture's runner-temp directories. The
follow-up comparison groups those names by role and checks the contents,
permissions and key/known-host pairings. This exception only applies to
new fixture files after the tests. Both locks, installed files and
compiler output keep their existing checks.

Linux Nextest passed 708 selected tests on the integration before
7c9b42b. In later Ohm builds, 55 config tests, 176 global installation
tests and 37 inspection diagnostics passed. Another focused run passed
17 help and five help-search tests. The linked and shared graph repairs
are described under the installation checks below. The command parity
workflow still needs a green run with these changes.

For PERF-008, preflight keeps the validated set of hoisted locations
for the lifetime of the immutable inventory. With a direct request count
large enough to skip preflight, each newly discovered hoist still needs
a production-edge check. All 36 partial publication tests passed on Linux.
A repeat cycle smoke check (four production packages, 4 KiB payloads)
retained eight files and made zero registry connections on both omission
and restoration. The forced restage control replaced 16,728 bytes each
time. Both locks and all installed files matched npm.

A 574-case Linux run found three failures in the upstream ls fixtures.
The mock supplies omit values directly, while npm ignores prod when
it arrives as a command-line omit value. The three fixtures now supply
the original array via project configuration and retain their snapshot
assertions. All 139 listing tests and seven dispatch tests then passed.
The dispatch suite checks the multiline org usage diagnostic and status.
Separate comparisons against the pinned CLI passed for positional
arguments after the separator, including an invalid tag, an invalid
package name and a short-circuited second operand. These focused reruns
do not constitute a passing workspace run.

The Linux dependency flag comparison passed all 2,000 generated graphs
against npm 12.2.3. Each of 400 edge combinations now also traverses a
cycle through a directory link and through two links to the same target.
Together the five layouts check 11,600 nodes, five flags per node and
92,800 decisions across eight omit masks. The first extended run exposed
a test harness difference. A linked package outside a workspace manages
its own dependencies. The comparison now calls the same location-aware
omission method as installation, matching Node.shouldOmit for every
node. No production flag values or omission rules changed.

[Workspace flags on 5b83b70](https://github.com/mkusaka/modpkg/actions/runs/52376666005)
matched npm 12.2.3 on 110 offline trees, including public and hidden
lock bytes. The 22 additional installs used the same cache and project
within each layout. They combined multiple includes with all three omit
flags in both argument orders, then restored the full installation.

The Linux comparison jobs build the debug CLI once per workflow and
share it only within the same run. In the [installation matrix](https://github.com/mkusaka/modpkg/actions/runs/52377298595)
on 5a5ddb1 all 261 comparisons passed across 2,880,906 entries. The
256 hidden locks and five matching absences agreed. The build took
48.67 s and artifact transfer steps took about 9.4 s in aggregate. The
[four builds on 6b3068e](https://github.com/mkusaka/modpkg/actions/runs/52374412619)
took about 222 s in aggregate. [Real project checks on 5b83b70](https://github.com/mkusaka/modpkg/actions/runs/52376665955)
passed all four jobs with about 66 s of build and transfer time, compared
with [228 s of compilation](https://github.com/mkusaka/modpkg/actions/runs/52374412519)
before sharing. These are single observations on different revisions,
excluding queueing, setup and tests. They do not measure wall time or
installer performance.

[Four project jobs on 5a5ddb1](https://github.com/mkusaka/modpkg/actions/runs/52377298545)
passed for lowdb, checkout, labeler and the Homebridge plugin template.
The two checkout runs reported 128 passing assertions in ten suites.
The two labeler runs matched all 130 assertions in five suites by name.
The checkout comparison now also checks assertion names and multiplicity
and compares the post-test trees. See the post-test comparison result above.

Linux stable Nextest passed all 800 selected tests on the integration
leading to 1325246. A separate focused run passed the final private
chain order assertion. The incremental smoke run validated all 42 rows
with four packages, 4 KiB payloads and one trial. These are functional
checks and provide no release throughput estimate.


[Linux installation comparison on 96a28b5](https://github.com/mkusaka/modpkg/actions/runs/52375583384)
passed all four shards. Across 87 projects, 261 installations matched
2,880,906 entries and 261 public lockfiles. The hidden lockfile matched
in 256 comparisons and was absent on both sides in five.
[Command and audit parity](https://github.com/mkusaka/modpkg/actions/runs/52375583409)
passed on the same revision. These results predate the changes below.

The Linux sharded stable run before 96a28b5 executed 5,337 Nextest
cases. Four failed initially. The two directory-bin regressions, strict
install diagnostics and lifecycle color case each passed in focused
reruns after fixes. All 13 doctests passed. These runs span revisions.
The Nextest evidence reader now rejects repeated identities, reused
sequence numbers, mixed run sizes and extra or incomplete summaries.
Filtered runs only contribute the passing tests actually present.

For the invalid-owner private chain, 54 pinned npm invocations produced
all six orders of the three sibling updates. Only this npm comparison
sorts the three complete child records. The parent, count, fields,
filesystem and native order remain checked. The two-child fixture
still compares against the two complete reports.

PERF-008 now retains verified production hoists across multiple levels.
The [incremental benchmark](tools/optimization-bench.md) includes a
reachable two-node cycle. In three Linux debug trials per operation,
omission and restoration preserved all eight files and both resulting
lockfiles matched npm. Forced restaging replaced 16,728 bytes each time.
All 35 partial reification tests passed, including rejection of an
unreachable cycle. This does not establish general incremental parity.

Strict source review now applies to a fresh linked Arborist tree as
well as incremental installs. The eight sibling cases passed locally.
A reviewed file source may be explicitly refused. A matching package
name without a source still leaves the hook unreviewed. Approved hooks
in project paths containing a POSIX PATH separator remain a difference:
the script launcher rejects ambiguous generated PATH entries.

The Linux registry comparison now runs the entire global installation
test binary. For an invalid owner with a private dependency, npm emitted
both child orders. The regression accepts both full npm reports and
checks fixed native order in preview and write mode. It passed after
the oracle adjustment. The CLI color regression also passed after
isolating host npm configuration in both child processes. A separate
stable Clippy run passed across the workspace with warnings denied.
The real-project workflow now includes reify, rebuild and bin link changes.

The Linux stable run before [dbe8625](https://github.com/mkusaka/modpkg/commit/dbe862567f93002411aab1b66f7de9f8dfa167cc66e696475abc3cac88dff254)
passed all 666 selected CLI and Arborist cases with the pinned oracle.
The [workspace lifecycle comparison](https://github.com/mkusaka/modpkg/actions/runs/52373941352),
[workspace flags](https://github.com/mkusaka/modpkg/actions/runs/52373941346) and
[upstream tree replay](https://github.com/mkusaka/modpkg/actions/runs/52373941528)
passed on that commit. The full installation comparison was cancelled.

The focused Nextest rerun of strict script rejection passed with the
separate error code and per-line label. A concurrent main change separated
preparation from rebuild validation for explicit parent segments in
directories.bin. All 21 normalization and change-report cases passed
locally with that change and a preparation fixture that excludes an
outside file. Rebuild still rejects these parent segments.

A Linux stable Nextest run of 611 CLI and Arborist tests passed with
the pinned npm oracle, including the original E403 notifier argument
and both invalid-leaf repair orders. These were focused tests on the
changes published in [7cb864f](https://github.com/mkusaka/modpkg/commit/7cb864f70b42a6042afe6ff4e44b4e409914fa38c0a40c9fd7346677067dfc9b).

The next linked installation replay matched all nine strategy transitions
and two external installs. The direct sibling fixture also matched strict
rejection and initial and repeated installs under both default review and
explicit file-source approval. npm ran preinstall, install and postinstall,
while prepare appeared only in the review. The Rust rollback fixture
checks that a failed hook leaves neither the new link nor a hidden lock.
Hook side effects in the sibling itself persist. Blanket approval alone
still does not authorize execution outside the project.

The linked installation comparison against npm 12.2.3 matched nine
strategy and omission transitions, two external-link passes and two
direct sibling installs with unapproved hooks. Strict mode reports
all four hooks, including prepare. The test compares the JSON error
after replacing only the executable name in the suggested commands.
A bare package name cannot authorize a sibling directory. Explicit
source refusals are covered separately in the Rust suite. Source-approved
execution and blanket approvals remain outside this result.

The previous stable workspace run passed 5,222 of 5,223 tests. The
registry advice test failed at argument parsing before reaching the mock
registry. The revised fixture passed alone, and 13 doctests passed.
The registry parser now accepts update-notifier switches. The E403
fixture again supplies the negative form to exercise this path.
For a named global repair of two invalid direct children, npm emitted
both child orders across repeated runs. The test accepts only those two
npm reports, requires the parent first and fixes the native output order.

[Linux at 2bf38f84](https://github.com/mkusaka/modpkg/actions/runs/52366803576/job/161972447145)
traced directory reads during partial plan preparation only. Both fixtures
had an installed directory with 16 empty scopes and a hidden lock. The
flat control scanned all 17 directories (34 getdents64 calls) before
rejecting incomplete metadata. The extra nested dependency exceeded the
direct request count, so that plan made zero directory reads. This probe
does not measure the cost of the subsequent full staging path.

[The ext4 and XFS runs at 7b3fa68f](https://github.com/mkusaka/modpkg/actions/runs/52366305638/job/161970751150)
also compared a flat edit with forced restaging. With 48 retained files
and no new connections, omitting and restoring one development dependency
on the shared production graph took 9.32–9.65 ms for partial publication
and 14.00–14.53 ms for restaging (range of three-run medians across
both operations and filesystems). These timings cover the flat layout.

The [Linux comparison for 167ed787](https://github.com/mkusaka/modpkg/actions/runs/52366481892)
matched 2,880,906 entries over 261 installations of 87 projects, including
261 public locks, 256 hidden locks and five paired hidden-lock absences.
[Real builds and tests](https://github.com/mkusaka/modpkg/actions/runs/52366482054)
passed for that revision. Its command comparison failed on an obsolete
ETAR expectation. A direct invalid-file comparison with npm 12.2.3 gave
TAR_BAD_ARCHIVE and the same error message as mod. All three local cache
file policy tests passed with the corrected assertion in bbf330ce.

Local Linux checks of the lifecycle, global update and workspace changes
passed 221 CLI integration tests with the npm oracle enabled, 341 CLI
unit tests, 54 config tests and 33 partial publication tests. The 101
global tests include current parents, missing branches, cycles, conflicts,
sibling edits and executable ownership. These counts describe overlapping
subsets of the workspace suite. They are not extra upstream mappings.

The [dependency flag step on 4a08a519](https://github.com/mkusaka/modpkg/actions/runs/52365772646/job/161968925116)
compared 1,200 graphs against npm 12.2.3. Each of the 400 pairs of
converging paths used three layouts for the cycle's last package:
hoisted, nested, or nested with another version at the root. The checks
covered five flags per node and 51,200 omission decisions across 6,400
nodes including roots. They do not cover every link or peer layout.

[Linux at 438118e3](https://github.com/mkusaka/modpkg/actions/runs/52365450840/job/161967843509)
matched npm 12.2.3 on the JSON error code, summary and detail for three
unrecognized archives, two truncated gzip streams and four gzip header
failures. The checks include exit status, selected stderr lines and
unchanged public locks. [Archive checks on e7de3fe](https://github.com/mkusaka/modpkg/actions/runs/52372195281)
extended the same assertions to all 16 rejection cases, including CRC,
size, reserved block type and invalid stored block length errors. Specific
deflate diagnostics cover the first block of each gzip member.

At [3f543a9d](https://github.com/mkusaka/modpkg/actions/runs/52362651566)
the live interruption step passed on Linux and macOS (SIGINT, SIGTERM,
SIGHUP) and Windows (Ctrl+C and Ctrl+Break). Each run paused a loopback
archive request during staging, checked that the process stayed alive
until release, then checked the existing modules, both lockfiles and
absence of staging, backup and restore directories. This covers an
interrupted download with scripts disabled.

[Linux at ca4e486f](https://github.com/mkusaka/modpkg/actions/runs/52363622204)
matched npm 12.2.3 on plain and compressed archives with top-level files
whose names disappear after stripping the first component. Later package
files remained readable and the hidden lock matched.

Local Linux verification of the Rust changes in 32e2fe67 passed 5,114
Nextest tests with no skips, 13 doctests, workspace Clippy with warnings
denied, and the Ohm build and check. The [Linux installation comparison
for 1006c6ae](https://github.com/mkusaka/modpkg/actions/runs/52360460173)
matched 2,880,906 entries across 261 installations of 87 projects.
All 261 public lockfiles matched. Hidden lockfiles matched in 256 cases
and were absent on both sides in the other five.

Before merging ff8b5c1e into 1006c6ae, local Linux Nextest passed all
5,082 tests without skips. After merging, 36 focused tests passed,
including the eleven numeric object key spellings. The local workspace
passed 13 doctests. These are local checks. The [Rust run for 1006c6ae](https://github.com/mkusaka/modpkg/actions/runs/52360460335)
was cancelled.

On Linux, the [usage comparison](tools/usage-parity.py) matched help
and usage text for 68 commands, 56 aliases and 11 subcommands, including
separate checks of 27 missing lifecycle manifests and nine nonexistent
prefixes. Targeted comparisons also covered missing script shells and
explore commands. The script tests use an isolated prefix to ensure
that a missing package cannot run a parent lifecycle by mistake.

The [Linux replay on c23b68e9](https://github.com/mkusaka/modpkg/actions/runs/52355831181)
again matched all 2,880,906 entries in 261 installs of 87 projects.
[Builds and tests](https://github.com/mkusaka/modpkg/actions/runs/52355831176)
and [command comparisons](https://github.com/mkusaka/modpkg/actions/runs/52355831160)
passed independently of the GNU metadata regression fixed in fbc22d88.

The Linux oracle job now compares three more suites against npm 12.2.3.
[Local projections](crates/cli/tests/pkg_projections.rs) cover empty fields,
numeric keys and literal arguments. [Registry projections](crates/cli/tests/view_projections.rs)
cover display depth, property order, missing fields across versions and JSON output.
[Registry options](crates/cli/tests/registry_json_options.rs) check how project
configuration and explicit switches interact for view, search and outdated.
The [composite lifecycle probe](tools/install-test-parity.py) checks that identical
install and test commands both run even when the CLI prints their command line
only once. Implicit restart uses independent stop and start notice histories.

[All three OS jobs on 26e82e22](https://github.com/mkusaka/modpkg/actions/runs/52352819179)
passed with no skipped cases in the primary Nextest runs. Windows passed
4,731 cases and macOS passed 4,907. The Windows pack checks covered the
manifest path, prefix selection, missing sources, invalid output paths
and loopback requests. The mapped-test job passed. Nine known differences
and five upstream skips retain separate regression coverage.

[Linux](https://github.com/mkusaka/modpkg/actions/runs/52352819103) matched
all 261 installations on 87 projects (2,880,906 entries).
[Windows and macOS](https://github.com/mkusaka/modpkg/actions/runs/52352819127)
matched 18 installations (165,546 entries) on three of the same projects.
Together the checks covered 279 public locks, 270 hidden locks and nine
paired absences. [All four real project checks](https://github.com/mkusaka/modpkg/actions/runs/52352819212)
passed on that same revision.

On 26e82e22, stable Linux Nextest passed 4,993 tests without skips,
including the linked owner rebuild under explicit script permission.
Clippy passed with warnings denied. The native install tests verify the
owner command and status on failure, including signal termination on Unix.

The [install lifecycle comparison](tools/install-test-parity.py) runs the pinned
CLI and the native binary offline in different directories. It checks the
outer command in composite hooks, dry runs with and without scripts,
lock visibility across install events, generated local dependencies and
manifest changes between CI hooks. Root scripts can modify the project
even during a dry run. Use `--ignore-scripts` to suppress install hooks.
A failed project postinstall can leave a committed dependency tree.
These checks cover local dependencies and do not demonstrate equivalent
failure handling for every registry, Git or workspace installation.

The [incremental probe](tools/bench-incremental.py) includes two retained
production parents that share a top-level dependency. In three local Linux
debug rotations with 24 retained packages, both locks and all installed
entries matched npm 12.2.3. Omit and restore each preserved all 48
retained files. Block outputs fell from 3,280 to 16 on omit and 3,416
to 152 on restore versus forced restaging. A staged mode mismatch
triggers the restaging control.

The [26e82e22 Linux release job](https://github.com/mkusaka/modpkg/actions/runs/52352819227/job/161924597953)
verified the shared edit benchmark on both filesystems. Each median
covers three offline runs. All 48 retained files survived each native
incremental run unchanged. The control restages those files.

| Filesystem | Edit | npm ms | mod restage ms | mod incremental ms | Block outputs, restage to incremental |
| --- | --- | ---: | ---: | ---: | ---: |
| ext4 | Omit | 258.51 | 12.44 | 8.37 | 3,280 to 16 |
| ext4 | Restore | 269.46 | 12.48 | 8.70 | 3,416 to 152 |
| XFS | Omit | 259.84 | 12.74 | 8.32 | 3,280 to 16 |
| XFS | Restore | 272.21 | 13.10 | 8.50 | 3,416 to 152 |

These measurements describe a flat, script-free installation with
retained production edges. They do not predict cold installation time.

On d969c37f, local Nextest passed 4,961 cases without skips and rustdoc
passed 13 tests. On that revision, [all 87 Linux projects](https://github.com/mkusaka/modpkg/actions/runs/52350363828)
matched over 261 installations and 2,880,906 entries. All public locks
matched. Both tools produced 256 identical hidden locks and omitted
the other five. [Real project builds and tests](https://github.com/mkusaka/modpkg/actions/runs/52350357687)
and [Arborist replay](https://github.com/mkusaka/modpkg/actions/runs/52350357780)
passed. [Command comparisons](https://github.com/mkusaka/modpkg/actions/runs/52350357949)
also passed. The [macOS and Windows comparisons](https://github.com/mkusaka/modpkg/actions/runs/52350357836)
added 18 installations and 165,546 entries. Public locks matched in
all 18 and both clients omitted the same four hidden locks. The remaining
14 hidden locks matched byte for byte. The Linux and macOS Rust test jobs
were cancelled. The [Windows suite](https://github.com/mkusaka/modpkg/actions/runs/52350357721/job/161916155617)
passed 4,701 of 4,702 tests. Its only failure was a nonblocking fixture
socket in pack_remote. Revision 11c1e404 restores blocking reads after
accept. The installation totals above are for d969c37f only.

The [direct URL](tools/workspace-remote.py) and [local Git](tools/workspace-git.py)
checks compare member and root manifests, both locks and complete trees
against npm 12.2.3. They exercise an anonymous addition with explicit
permission followed by a frozen root-permission install. The Git check
advances the repository after installation. The remote check forbids
any network request during the replay. Each matched 11 entries at both
steps on Linux. A pristine anonymous request needs broader permission
during name discovery than a named request. The Rust fixtures also check
existing links without locks, virtual links and linked installation.
Separate native regressions reject a URL supplied only by a lock and
a local Git commit that differs from the declared pin. These stricter
checks are not counted as npm parity.

The checks following 8a566704 run npm 12.2.3 and the native binary in
separate prefixes. Both composite commands keep the original invocation
directory inside a member. Clean installs reject global mode before
removing the installed tree, writing either lock or running the test
hook. Explicit global install-test uses the requested prefix for its
test manifest. An inherited prefix alone leaves the test in the caller's
project. The comparison normalizes the executable name in the ECIGLOBAL
summary.

A root package can list a member file explicitly in its files array.
When a nested package.json and .npmignore coexist in a workspace tree,
npm can include files explicitly ignored by that nested package. The
native packer still excludes those files. The separate regression for
that case does not count toward npm parity.

Local checks for the changes following d2eb4417 used npm 12.2.3 as the
oracle. [Composite command comparisons](tools/install-test-parity.py)
check dry-run hooks and selected workspaces for both it and cit, including
the child command name, public lock and hidden lock. The pack comparisons
cover implicit members, explicit prefixes, layered config files, relative
destinations and the lifecycle environment. Direct symbolic links used as
manifest or tarball inputs are still rejected. This stricter policy is
covered separately from npm parity.

The [lifecycle environment comparison](tools/optimization-bench.md#lifecycle-numbers-and-search-paths)
matched npm 12.2.3 on Linux for 40,001 numeric values and 1,638 supplied
PATH combinations. CI covers 18 numeric tokens and six PATH combinations.
The probe builds commands without executing scripts.

The [archive replay](tools/tarball-parity.py) accepts gzip names and comments
of 66,000 bytes with a valid header CRC. The decoder discards these fields
without buffering them. A corrupt header checksum, unsupported compression
method and a short non-gzip suffix now produce exit 253 on both sides.
A truncated trailer still produces 251. The in-memory and buffered tests
cover member boundaries and distinguish corruption from truncation.

On 46a1458a, [stable Rust](https://github.com/mkusaka/modpkg/actions/runs/52337618503)
passed 4,857 Linux, 4,744 macOS and 4,602 Windows tests without skips.
[The reconciled ledger](https://github.com/mkusaka/modpkg/actions/runs/52337618503/job/161883203760)
counts 4,719 literals backed by Nextest. The two other mapped literals
are compile-fail doctests. All 3,255 reviewed dynamic inputs have passing
tests. Nine known literal differences and five upstream skip sites remain
outside those parity counts.
[Linux installs](https://github.com/mkusaka/modpkg/actions/runs/52337618522)
matched 2,880,906 entries over 261 runs on 87 projects, including 261 public
and 256 hidden lock digests and five paired absences. All four
[real builds and tests](https://github.com/mkusaka/modpkg/actions/runs/52337618616)
passed. The [workspace lifecycle](https://github.com/mkusaka/modpkg/actions/runs/52337618514)
and [Arborist replay](https://github.com/mkusaka/modpkg/actions/runs/52337618558)
also passed. [Windows and macOS](https://github.com/mkusaka/modpkg/actions/runs/52337618523)
added 18 comparisons on three repositories. All 165,546 entries, 18 public
locks and 14 hidden locks matched, with four paired hidden lock absences.
The following global repair and multi-source link changes postdate this evidence.

On fa8eccfb, [Linux](https://github.com/mkusaka/modpkg/actions/runs/52335225151)
and [Windows and macOS](https://github.com/mkusaka/modpkg/actions/runs/52335225308)
matched the earlier totals of 3,046,452 entries, 279 public locks, 270
hidden locks and nine paired absences.

[Full installation comparison on c8b98a1c](https://github.com/mkusaka/modpkg/actions/runs/52332474115)
passed all 261 Linux runs across the 87 pinned repositories. The four
shards checked 2,880,906 entries, 261 public lockfiles and 256 hidden
lockfiles. Both tools omitted the hidden file in the other five runs.
[macOS and Windows](https://github.com/mkusaka/modpkg/actions/runs/52332474252)
added 18 runs on three of those repositories, with 165,546 matching
entries, 18 public locks, 14 hidden locks and four paired absences.
The combined count is 3,046,452 entries in 279 runs, with 87 distinct
repositories. [The stable Rust matrix](https://github.com/mkusaka/modpkg/actions/runs/52332474116)
passed the Linux, macOS and Windows jobs and the mapped-test check.
[Command and audit parity](https://github.com/mkusaka/modpkg/actions/runs/52332474096)
passed on the same revision. These runs precede the pack and global
update changes described below.

[Linux materialization on fa8eccfb](https://github.com/mkusaka/modpkg/actions/runs/52335225163/job/161864207402)
used 131 read and write calls with a 64 KiB buffer versus 1,027 at
8 KiB. The separate filesystem probe cloned all seven XFS snapshots
and streamed all seven ext4 snapshots. See the [release measurements](tools/optimization-bench.md)
for workload details. These timings apply to snapshot copies only.

On c8b98a1c, [all four project builds and tests](https://github.com/mkusaka/modpkg/actions/runs/52332474080)
passed for lowdb, homebridge-plugin-template, checkout and labeler.
[Ubuntu](https://github.com/mkusaka/modpkg/actions/runs/52332474116/job/161854815159)
passed 4,829 Nextest cases without skips. The same job compared
initializer output and workspace lockfiles with the pinned CLI.
[The inventory](https://github.com/mkusaka/modpkg/actions/runs/52332474081)
still separates nine literal differences and five skipped dynamic sites
from passing ports.

[The native HTTP/3 release experiment](https://github.com/mkusaka/modpkg/actions/runs/52332474043/job/161854813717)
on c8b98a1c verified payloads, socket reuse, certificate rejection and
the cost of unavailable UDP. Median fresh, pooled and TCP-only times
favored the existing client. PERF-020 retains the production transport.
[The offline lifecycle job](https://github.com/mkusaka/modpkg/actions/runs/52332474069/job/161854813470)
passed on the same revision. It exercised both workspace tarball and
directory additions, clean installs and hidden-only lockfile headers.

[The eed7b958 Linux corpus](https://github.com/mkusaka/modpkg/actions/runs/52329557268)
matched npm in all 261 installations across 87 pinned projects. The
2,880,906 entries and all public and hidden lock digests matched the
9e86e503 comparison. All 261 public locks were present. Hidden locks
were present for 256 installs and absent on both sides for five.
[macOS and Windows](https://github.com/mkusaka/modpkg/actions/runs/52329557281)
added 18 installations and 165,546 entries. Across all three platforms,
279 comparisons covered 3,046,452 entries and 279 public lockfiles.
There were 270 hidden files and nine matching absences. These corpus
installs disable scripts. Lifecycle coverage is separate.

[Linux on eed7b958](https://github.com/mkusaka/modpkg/actions/runs/52329557297/job/161844806404)
passed all 4,818 Nextest cases with zero skips, also reproduced locally
with stable Cargo. The later CLI comparison failed when an ancestor
manifest changed which project npmrc was loaded during init. Check
standalone and nested invocations separately, including the second
invocation after the child manifest exists.
[The workspace and archive job](https://github.com/mkusaka/modpkg/actions/runs/52329557318/job/161844778398)
passed. An additional local comparison found different ignore-file
precedence when a tar member included an explicit dot directory.
The extraction tests now distinguish archive names from output paths.

[Linux inventory tracing](https://github.com/mkusaka/modpkg/actions/runs/52329557142/job/161844778190)
matched both npm graphs. PERF-009 reduced readlink calls to three on
both layouts. The mixed layout showed no latency improvement. See
[the measurements](tools/optimization-bench.md#listing-installed-trees-perf-009).
[The lowdb allocator replay](tools/optimization-bench.md#offline-allocator-replay-on-lowdb)
retained the 819-entry tree on 21 installs. jemalloc increased peak RSS
on all six measured pairs and did not consistently improve elapsed time.
The [native HTTP/3 experiment](tools/optimization-bench.md#native-loopback-transport-comparison)
uses a separate workspace and loopback server. Pooled requests and UDP
loss still favor the current client in the local debug measurements.

[Dependency flags on 49e0c9a3](https://github.com/mkusaka/modpkg/actions/runs/52326319189/job/161833672634)
matched the pinned Arborist on 400 five-node graphs. All eight omit sets
were evaluated at each node (16,000 decisions). The same job compared
88 offline trees including the public and hidden lockfiles.
[The Linux corpus](https://github.com/mkusaka/modpkg/actions/runs/52324051265)
and [platform checks](https://github.com/mkusaka/modpkg/actions/runs/52324051306)
passed on 14adb229. These runs do not verify subsequent changes.
The Windows lifecycle test on 49e0c9a3 compared the expanded temporary
directory to an 8.3 spelling of the same path. Resolve both operands
before computing the member path and retain the exact event assertions.

[Foreground comparisons on 339ea574](https://github.com/mkusaka/modpkg/actions/runs/52323325324/job/161823338563)
passed all five tests with local archives. The selected workspace cases
compared ci and install with a member alone, a member plus the root and
workspaces disabled. The linked case resolved a private executable and
a sibling dependency through NODE_PATH. Both lockfiles were compared.
[The 024ad354 corpus](https://github.com/mkusaka/modpkg/actions/runs/52318980477)
repeated the full Linux comparison with identical entry and lock digests
for all 261 installations relative to d519ad07.
[Manifest reads on 9e86e503](https://github.com/mkusaka/modpkg/actions/runs/52321716606/job/161817894664)
saved 2,000 allocations, 998 reallocations and 143,434 requested bytes
per 1,001-node scan for fresh, reusable and stale metadata. Retained
bytes were unchanged. These allocation results do not measure latency.

[Archive and lifecycle parity on 9e86e503](https://github.com/mkusaka/modpkg/actions/runs/52321716677/job/161817894467)
matched the private v2 and root v1 bin selections and PATH entries for
ci and install. The archive fixture covered gzip data in a .tar file,
plain tar data in a .tgz file and device and FIFO headers mixed with
regular files. Both clients ignored the special entries, kept the bytes
of a regular file with a duplicate device name and wrote identical locks.
Both rejected a bad gzip size with exit 253 and an unchanged public lock.

[Optional lifecycle failures on 3cc163ba](https://github.com/mkusaka/modpkg/actions/runs/52320859972/job/161815014461)
matched npm for ci and install at preinstall, install and postinstall.
The required sibling completed, the failed package and its executable
were absent and both locks matched. The nested PATH case is separate.
[Linux on d519ad07](https://github.com/mkusaka/modpkg/actions/runs/52318414843)
matched all 2,880,906 entries in 261 installs across 87 projects, with
261 public locks, 256 hidden locks and five shared absences.
[Arborist on 62963ba1](https://github.com/mkusaka/modpkg/actions/runs/52320511347/job/161813784279)
used 456,000 fewer retained bytes on the repeated-name inventory than
d7797605 and unchanged retained bytes on the all-distinct inventory.
See [allocation measurements](tools/optimization-bench.md) for the
separate RSS measurements and the two discarded implementations.

[The dbabf279 Rust matrix](https://github.com/mkusaka/modpkg/actions/runs/52316542664)
passed on Linux, macOS and Windows, including the combined mapping check.
[Foreground scripts on 024ad354](https://github.com/mkusaka/modpkg/actions/runs/52318980124/job/161808531940)
matched 36 hook and bin events across ci, install and rebuild using local
archives with explicit script permissions. The initial ci with scripts
disabled produced no events. Denied packages did not run.
These checks cover controlled fixtures. Real project builds are tracked separately.

[Linux installs on d7797605](https://github.com/mkusaka/modpkg/actions/runs/52315206422)
matched 87 projects under 261 script-disabled conditions.
[Windows on dbabf279](https://github.com/mkusaka/modpkg/actions/runs/52316542664/job/161800151868)
passed 4,546 Nextest cases, including the corrected config path check.
[Foreground hooks on d519ad07](https://github.com/mkusaka/modpkg/actions/runs/52318415088/job/161806584763)
matched all 12 events for ci and install, including which executable
won a name collision, the denied hook and both lockfiles. Rebuild after
an initial script-disabled installation is a separate case.

[Linux on 36c9ec6a](https://github.com/mkusaka/modpkg/actions/runs/52311960886)
and [the two platform jobs](https://github.com/mkusaka/modpkg/actions/runs/52311961066)
matched all 279 installations and 3,046,452 entries. Every public lock
and all 270 present hidden locks matched, with nine absent on both sides.
[Negative alias checks on d7797605](https://github.com/mkusaka/modpkg/actions/runs/52315206461/job/161795575400)
rejected mismatched names and versions even with matching archive integrity.
The existing installation and both locks were preserved on ext4 and XFS.

[All four real projects passed on d7797605](https://github.com/mkusaka/modpkg/actions/runs/52315206584).
[Labeler](https://github.com/mkusaka/modpkg/actions/runs/52315206584/job/161795577478)
matched 11,453 installed entries and both locks. TypeScript and ncc
produced the same 127-entry project snapshot after building and after
testing. Both clients passed the same 130 Jest cases across five suites.
Checkout passed 128 tests per client and lowdb passed 27. The Homebridge
fixture passed lint, compilation and local registration checks.

[The first labeler run on da678d1c](https://github.com/mkusaka/modpkg/actions/runs/52313692333/job/161790396444)
matched the installed trees, both locks and the complete build output.
The npm test report contained 130 passing cases in five suites. The
inventory initially omitted add-labels.test.ts and rejected the report
before the native run. Compare all five suites, including per-suite counts
and duplicate test titles. [Windows on 36c9ec6a](https://github.com/mkusaka/modpkg/actions/runs/52311960894/job/161784535725)
passed 4,545 of 4,546 tests. The expected global config path must use
native separators for both components.

[Command checks on 36c9ec6a](https://github.com/mkusaka/modpkg/actions/runs/52311960846/job/161784536261)
passed the eight layered configuration cases, including the exact
user, global and cache paths in lifecycle processes and the literal
argument tail. [Workspace checks](https://github.com/mkusaka/modpkg/actions/runs/52311960823/job/161784534844)
passed 200 Rust tests and all 88 offline trees, including previews
with independent root and member dependencies. The format job flagged
two Rust files. [Windows and macOS on 38e2459b](https://github.com/mkusaka/modpkg/actions/runs/52306951212)
also passed all 18 comparisons for the three platform fixtures.

[The Rust matrix on 38e2459b](https://github.com/mkusaka/modpkg/actions/runs/52306951246)
passed 4,774 Linux, 4,672 macOS and 4,540 Windows Nextest cases and
the combined test mapping check. [The command comparison on aba8cbb4](https://github.com/mkusaka/modpkg/actions/runs/52309348689/job/161775712055)
found that an explicit global configuration file was read but its path
was missing from the lifecycle environment. The prefix-derived default
must remain distinct from the CLI override.

[Workspace checks on aba8cbb4](https://github.com/mkusaka/modpkg/actions/runs/52309348644/job/161775711308)
passed 199 tests and all 88 complete offline installations. The tests
include transitive dry-run order, declared local workspace dependencies
with member discovery disabled and scoped installs including the root.
[All 261 Linux comparisons on 38e2459b](https://github.com/mkusaka/modpkg/actions/runs/52306951259)
matched 0aad2901, including all 2,880,906 filesystem entries and both
lockfile digests.

[The Rust matrix on b4993866](https://github.com/mkusaka/modpkg/actions/runs/52304926044)
passed 4,772 Linux, 4,670 macOS and 4,538 Windows Nextest cases,
formatting, Clippy, doctests and the combined inventory check.
[Linux](https://github.com/mkusaka/modpkg/actions/runs/52304926130)
and [platform](https://github.com/mkusaka/modpkg/actions/runs/52304926000)
comparisons matched on all 279 installations including both lockfiles.
[Scoped checks on 38e2459b](https://github.com/mkusaka/modpkg/actions/runs/52306951176/job/161767622416)
passed 196 Rust tests and 88 complete installations. These include
fresh and swapped-link previews. [Script checks](https://github.com/mkusaka/modpkg/actions/runs/52306951183/job/161767622472)
matched ten modern, five invalid or corrected and seven legacy lifecycle
selectors. [The three real project jobs](https://github.com/mkusaka/modpkg/actions/runs/52306951290)
also passed.

[Linux on 0aad2901](https://github.com/mkusaka/modpkg/actions/runs/52303053021)
matched 261 installations across 87 projects. [Windows and macOS](https://github.com/mkusaka/modpkg/actions/runs/52303052935)
each matched nine installations across three projects. In total, 279
comparisons covered 3,046,452 entries, 279 public locks and 270 present
hidden locks. Nine hidden locks were absent on both sides.
[Command checks on b4993866](https://github.com/mkusaka/modpkg/actions/runs/52304926122/job/161760757530)
verified six lifecycle marker comparisons and five option validity and
argument boundary cases. [Workspace checks](https://github.com/mkusaka/modpkg/actions/runs/52304925921/job/161760752445)
passed 195 tests including six scoped JSON previews and 88 complete
tree comparisons. Plain-text previews are a separate check.

[The Rust workflow on 3041553f](https://github.com/mkusaka/modpkg/actions/runs/52300989341)
passed formatting, Clippy, doctests, Nextest and the combined mapping
check. Linux ran 4,764 tests, macOS 4,665 and Windows 4,533 with zero
skips in each full Nextest run. The nine known differences remain outside
the equivalence count. [The full project corpus on 9f82c7c3](https://github.com/mkusaka/modpkg/actions/runs/52299761505)
matched 3efe2343 on all 261 results. [The cache experiment on c624efe0](https://github.com/mkusaka/modpkg/actions/runs/52301902570)
measured one 4 MiB file. Candidate staging is test-only and does not
authorize reuse across CLI invocations.

[Workspace checks on c624efe0](https://github.com/mkusaka/modpkg/actions/runs/52301902543/job/161750593110)
passed 194 Rust tests and all 88 offline installation comparisons. This
includes the six combinations that previously retained orphan store
entries. [Scripted rebuild and archive checks](https://github.com/mkusaka/modpkg/actions/runs/52301902557/job/161750593062)
also passed on this revision. These fixtures exercise lifecycle scripts
independently from the script-disabled project corpus.

[All 261 script-disabled comparisons on 3efe2343](https://github.com/mkusaka/modpkg/actions/runs/52299311446)
matched the corresponding rows on 07569d79. [The expanded workspace
matrix on e113e817](https://github.com/mkusaka/modpkg/actions/runs/52300885326/job/161747209759)
matched 82 of 88 conditions. Six combinations of linked workspace
selection and omission left orphan store entries despite identical
lockfiles. Verify the installed paths after excluding omitted owner
edges from workspace traversal.

[Workspace comparison on 9f82c7c3](https://github.com/mkusaka/modpkg/actions/runs/52299761497/job/161743448643)
passed all 193 Rust tests and 76 full comparisons, including the test
for preserving an explicit dependency on an unselected workspace. The
new omission combinations are separate from that result.
[Command comparisons on 3efe2343](https://github.com/mkusaka/modpkg/actions/runs/52299311527/job/161742259100)
verified the global missing manifest diagnostic with plain, JSON and
silent JSON output.

[Workspace checks on 3efe2343](https://github.com/mkusaka/modpkg/actions/runs/52299311939/job/161741929510)
passed 192 Rust tests and all 76 installation comparisons. The two
scoped replays matched all 88 entries each, including exact symlink text
and the public and hidden locks. These runs predate the separate case
with an explicit root dependency on an unselected workspace.

[The full corpus on 07569d79](https://github.com/mkusaka/modpkg/actions/runs/52295830910)
matched 088792df on all 261 rows from 87 repositories including every
entry hash, symlink target and both lock hashes. These comparisons ran
with scripts disabled. [The command job on 9987f27f](https://github.com/mkusaka/modpkg/actions/runs/52297407933/job/161738648441)
passed the force warning, prefix and config operand comparisons.
[Launcher timings](tools/optimization-bench.md#performance-status)
measure the installed command separately from the native executable.

[The OS matrix on 07569d79](https://github.com/mkusaka/modpkg/actions/runs/52295830840/job/161741246662)
confirmed 4,719 mapped literal tests and 3,255 dynamic inputs across
Linux, Windows and macOS. Two mapped compile-fail doctests passed
separately. Nextest passed 4,756/4,756 on Linux, 4,657/4,657 on macOS
and 4,525/4,525 on Windows. The format job failed on a test array.
[Scoped replay on 9987f27f](https://github.com/mkusaka/modpkg/actions/runs/52297407923/job/161735555750)
matched the fresh root-only cases but eight retained store symlinks
used a different relative spelling. Check link text as well as the
resolved destination.

[Linux on 07569d79](https://github.com/mkusaka/modpkg/actions/runs/52295830840/job/161730277410)
passed all 4,756 Nextest cases, both mapped compile-fail examples, 67
additional tests and linked comparisons including two external installs
with identical public and hidden locks. [The npm probe](https://github.com/mkusaka/modpkg/actions/runs/52295830948/job/161735105697)
showed that an implicit global installation from an empty project reports
ENOENT (exit 254 on Linux). Only an explicit empty package argument should
report the usage error. This supersedes the initial empty-directory
expectation below.

[All 87 projects on 088792df](https://github.com/mkusaka/modpkg/actions/runs/52294623267)
matched across 261 script-disabled installs and 2,880,906 entries.
All 261 public locks and 256 present hidden locks matched byte for byte.
Both clients omitted the other five hidden locks. All 261 result rows
were identical to 089e49e8. [Command parity](https://github.com/mkusaka/modpkg/actions/runs/52294623394/job/161729991403)
passed on that revision. [Real project builds and tests on 07569d79](https://github.com/mkusaka/modpkg/actions/runs/52295830873)
passed for all three projects.

[Workspace checks on 07569d79](https://github.com/mkusaka/modpkg/actions/runs/52295830879/job/161730278000)
passed 192 Rust tests and all 72 installation comparisons including both
lockfiles. The four previously failing linked cases matched 36 entries
without the root and 74 with it for each of ci and install. Replaying a
selection after an existing full install exercises a different path.
[Linux on 259dee6e](https://github.com/mkusaka/modpkg/actions/runs/52294291814/job/161725195373)
passed 4,749 Nextest tests and 67 npm checks but failed the external
sibling hidden-lock comparison, before the fix in 088792df.

[macOS on 259dee6e](https://github.com/mkusaka/modpkg/actions/runs/52294291814/job/161725195973)
passed all 4,650 Nextest cases and 23 additional comparisons, including
the two regressions below. The linked hidden lock is checked separately
on Linux. [Workspace comparisons on 088792df](https://github.com/mkusaka/modpkg/actions/runs/52294623290/job/161726301528)
passed the previous 68 conditions. Each of four new scoped linked cases
had a hidden lock mismatch. Omitting the root also exposed three extra
root links. Compare the projected ideal metadata and physical selection
separately on fresh and repeated installs.

[Nextest on f7b07e79](https://github.com/mkusaka/modpkg/actions/runs/52291782203)
passed 4,731/4,733 on Linux, 4,632/4,634 on macOS and 4,500/4,502 on
Windows. The same two tests failed on all three hosts (repeated external
links and an empty global request). The Linux linked comparison also
found the authorized sibling missing from the hidden lock on the first
install. The public lock and all other entries matched. Verify both
passes after copying the sibling metadata into the linked hidden lock.

[Real projects on f7b07e79](https://github.com/mkusaka/modpkg/actions/runs/52291782049)
passed for lowdb, actions/checkout and the Homebridge plugin template.
[Command checks on the same revision](https://github.com/mkusaka/modpkg/actions/runs/52291782281/job/161720889843)
passed global updates with separate option operands. The empty-directory
test failed. The npm install test with an explicit empty operand and the
case with no operands need separate assertions.

See the [performance status](tools/optimization-bench.md#performance-status)
for measurements and remaining limitations by PERF ID. The
[workspace checks on f7b07e79](https://github.com/mkusaka/modpkg/actions/runs/52291782170/job/161717682703)
passed 171 Rust tests and 68 offline comparisons including both lockfiles.
These results predate the filtered linked-layout cases.

[The command comparison at 2893f09b](https://github.com/mkusaka/modpkg/actions/runs/52291248758/job/161716457379)
matched the missing-prefix diagnostic, global install and update reports,
the bare global project link, workspace errors and pkg output. Its
empty-directory usage test failed because the new default tried to load
a nonexistent manifest. See the later npm probe above for the corrected expectation.
[macOS at 757907b6](https://github.com/mkusaka/modpkg/actions/runs/52290676275/job/161713193151)
passed 4,624 of 4,625 Nextest cases and all 18 additional comparisons.
An existing linked sibling was rejected on replay. Rechecking the
explicit directory grant must never grant traversal into the sibling.

[Linux at 089e49e8](https://github.com/mkusaka/modpkg/actions/runs/52289850601/job/161710433241)
passed 4,718 Nextest cases, 67 additional comparisons and the two mapped
compile-fail examples. The npm search formatter matched the native
short and long results on the upstream fixtures. [Workspace checks at
757907b6](https://github.com/mkusaka/modpkg/actions/runs/52290676208/job/161713193054)
passed 169 tests and 68 complete comparisons including hidden locks.

[Linux at 089e49e8](https://github.com/mkusaka/modpkg/actions/runs/52289850675)
again matched all 87 projects in all 261 conditions with the same
per-project summaries as eefc6bbf. [The command job](https://github.com/mkusaka/modpkg/actions/runs/52289850725/job/161712815498)
passed the nested named update comparison and 12 shared preference
checks. Its missing-prefix install preview still hit the earlier ENOENT
difference, before the separate preview fix.

[Cross-platform reconciliation at eefc6bbf](https://github.com/mkusaka/modpkg/actions/runs/52287570555/job/161711845310)
matched 4,719 literal entries to passing Nextest cases and two to
compile-fail doctests. It also matched 3,255 dynamic cases, 214 parent
calls, 123 outside calls and 196 standalone calls. Nine known differences
and five upstream skip sites have passing regression checks. These last
two groups do not count as equivalent upstream behavior.

[The scoped incremental baseline](https://github.com/mkusaka/modpkg/actions/runs/52289421155/job/161708999432)
and [candidate](https://github.com/mkusaka/modpkg/actions/runs/52289850762/job/161710432087)
used ext4 and XFS. Comparing a pinned descriptor with a no-follow
directory-relative stat reduced selected calls from 564 to 510 with
default workers and from 553 to 499 with one worker on both filesystems.
Both retained four renameat2 calls. This measures syscall counts only.

[macOS at 13ee86b0](https://github.com/mkusaka/modpkg/actions/runs/52288968582/job/161707479309)
passed 4,614 Nextest cases including the nine-page Markdown search and
linked removal tests. This run did not invoke the pinned search formatter.

[The global comparison at 4fd97684](https://github.com/mkusaka/modpkg/actions/runs/52289421207/job/161710184213)
confirmed that explicit unlinking preserved the linked package and its
dependencies. npm rejected the install preview on a missing prefix with
ENOENT. The report comparison now seeds the same empty global directory
for both clients. A separate registry preview test compares the missing-prefix error,
including the first absent component, exit status and both output streams.

[The dedicated BOLT run](https://github.com/mkusaka/modpkg/actions/runs/52288968690/job/161707478372)
measured six pairs with the same checkout input as the PGO experiment.
All 16,734 entries matched npm. Median elapsed time fell from 591.04 to
584.75 ms, but peak RSS rose from 30,776 to 33,374 KiB and binary size
increased from 25,316,296 to 31,639,856 bytes. BOLT stays opt-in.

[All three test jobs at eefc6bbf](https://github.com/mkusaka/modpkg/actions/runs/52287570555)
passed Clippy, Nextest and doctests. Linux passed 4,709 tests, macOS
4,611 and Windows 4,479, with no skips. The additional npm comparisons
passed 63 Linux and 15 each on macOS and Windows. Windows repeated the
lease takeover check 20 times. [Platform samples](https://github.com/mkusaka/modpkg/actions/runs/52287570591)
matched npm in all nine conditions on each platform, with 165,546
entries, 18 public and 14 present hidden locks across both runners.

[Workspace comparisons at 089e49e8](https://github.com/mkusaka/modpkg/actions/runs/52289850744/job/161710432427)
passed 167 checks including member-relative paths and 68 exact trees.

[The Linux corpus at eefc6bbf](https://github.com/mkusaka/modpkg/actions/runs/52287570587)
matched all 87 projects and 261 conditions. All 2,880,906 entries, 261
public locks and 256 present hidden locks yielded the same summaries as
1f452fbb. Both tools omitted the hidden lock in the other five cases.
[macOS](https://github.com/mkusaka/modpkg/actions/runs/52287570555/job/161702795977)
passed all 4,611 Nextest cases, two mapped compile-fail examples and 15
additional pinned comparisons.

[Workspace checks at eefc6bbf](https://github.com/mkusaka/modpkg/actions/runs/52287570599/job/161702795605)
passed 166 checks and matched 68 offline trees. The new help-search
fixture uses the nine upstream Markdown pages, checking ranking, front
matter, context, color and the pinned formatter's short and long output.
The native CLI looks under share/mod/docs/content relative to its install
prefix, with built-in topics when documentation is absent. The comparison
fixes file order before ranking because upstream reads files concurrently.

[Nextest at 1f452fbb](https://github.com/mkusaka/modpkg/actions/runs/52283506166)
passed 4,705/4,706 on Linux, 4,607/4,608 on macOS and 4,475/4,476 on
Windows. All three failed the same save-exact assertion. The revised
test distinguishes a disabled option from restoring a prefix already
cleared at a lower config layer. A separate seven-case fixture compares
the generated workspace manifest and lock against npm.

[Full Linux installations at 1f452fbb](https://github.com/mkusaka/modpkg/actions/runs/52283506091)
matched all 261 conditions on 87 projects. The 2,548,277 files,
326,645 directories and 5,984 links produced the same per-project
summaries as 17d61a82, including all public locks and 256 present
hidden locks. Five pairs had no hidden lock.
[Windows and macOS](https://github.com/mkusaka/modpkg/actions/runs/52283506165)
also passed nine conditions each on three pinned projects, with
82,974 and 82,572 entries respectively.

[Linux at 114bd160](https://github.com/mkusaka/modpkg/actions/runs/52280527192/job/161679435464)
passed all 4,693 Nextest cases. The separate smoke comparison timed out
downloading npm/cli twice. The later full Linux run compared the same
pinned npm/cli revision successfully. [macOS at 114bd160](https://github.com/mkusaka/modpkg/actions/runs/52280527192/job/161679435426)
passed all 4,601 Nextest cases.

[All three project jobs at 1f452fbb](https://github.com/mkusaka/modpkg/actions/runs/52283506237)
passed. [The macOS installation sample](https://github.com/mkusaka/modpkg/actions/runs/52283506165/job/161689232713)
matched three projects, nine conditions, 82,572 entries, nine public locks
and seven present hidden locks. Two pairs omitted the hidden file.

[Command parity at eefc6bbf](https://github.com/mkusaka/modpkg/actions/runs/52287570628/job/161702796369)
checked complete usage and help for 68 commands, 56 aliases and 11
subcommands, including exit codes, stderr and final newlines after
substituting the CLI name. The seven workspace boolean cases matched
npm. Six install and six update profiles matched manifests and both
lockfiles. [All three project jobs](https://github.com/mkusaka/modpkg/actions/runs/52287570600)
passed on that revision.

[Linux release comparison at eefc6bbf](https://github.com/mkusaka/modpkg/actions/runs/52287570623/job/161702794542)
measured six paired offline installs of actions/checkout with scripts
disabled. Baseline and PGO medians were 491.97 and 478.73 ms. The
median paired change was -13.07 ms and -3,862 KiB of peak RSS. This
host lacked BOLT, so this result applies only to PGO.

The inventory now reconstructs the three Windows shim skip branches
from the pinned shell list, arguments and full-path exceptions. The
seven unavailable-shell labels, four Cygwin exclusions and eight
name-only exclusions are conditional. They do not count as test passes.

[macOS at 44833f9a](https://github.com/mkusaka/modpkg/actions/runs/52276357722/job/161665491016)
passed 4,581 Nextest cases and both mapped compile-fail examples. This
does not validate the later workspace, config or partial install changes.

[Windows at 114bd160](https://github.com/mkusaka/modpkg/actions/runs/52280527192/job/161679435389)
passed 4,467 of 4,469 Nextest cases. Two new outdated checks found
mixed separators in absolute paths. Keep npm's forward slashes in logical
locations, but use platform-native paths for absolute locations. Both checks passed on Windows at 1f452fbb.

[The scoped install baseline](https://github.com/mkusaka/modpkg/actions/runs/52280527219/job/161679434668)
replaced all eight unaffected files and the parent scope on ext4 and XFS.
The new scoped path requires at least one verified retained sibling per
scope. The same benchmark checks both removal and restoration.

[The 17d61a82 Linux corpus](https://github.com/mkusaka/modpkg/actions/runs/52279447111)
matched all 87 projects in 261 conditions. The 2,880,906 entry records,
261 public lock digests and 256 present hidden lock digests yielded the
same 261 summaries as 354e0ac9. Both tools omitted the hidden file in five
conditions. [Linux Nextest at 17d61a82](https://github.com/mkusaka/modpkg/actions/runs/52279447134/job/161675797320)
passed 4,690 tests and both mapped compile-fail doctests.

[The 114bd160 workspace suite](https://github.com/mkusaka/modpkg/actions/runs/52280527152/job/161679434483)
passed 160 focused tests and 68 installation comparisons. This includes
configured member precedence and named, transitive and disabled workspace
outdated checks against the pinned npm CLI.

[Windows at 92ac8718](https://github.com/mkusaka/modpkg/actions/runs/52278325548/job/161672049116)
passed 4,459 Nextest cases. [The Windows installation sample at af1e3493](https://github.com/mkusaka/modpkg/actions/runs/52277535360/job/161669391793)
matched lowdb, checkout and jQuery over nine conditions and 82,974 entries.
All nine public locks and seven present hidden locks matched. Two pairs
had no hidden file.

[Linux at af1e3493](https://github.com/mkusaka/modpkg/actions/runs/52277535280/job/161669392159)
passed all 4,675 Nextest cases, Clippy, doctests, the CLI comparisons
and the selected installation fixtures. This job does not include the
full 87-project comparison. [Workspace checks at 17d61a82](https://github.com/mkusaka/modpkg/actions/runs/52279447156/job/161675796918)
passed 119 tests and all 68 complete offline tree comparisons.

[The af1e3493 command and audit run](https://github.com/mkusaka/modpkg/actions/runs/52277535291/job/161671901072)
passed the ordered 190-field and 186-getter comparison, five override
layers, array and scalar INI types, editor arguments, seven file updates,
short and long listings and the mixed-edit rollback tests. The previous
save-prefix ordering failure was resolved. This is a focused comparison.

[Workspace tests at 92ac8718](https://github.com/mkusaka/modpkg/actions/runs/52278325602/job/161672049324)
passed 112 focused Rust cases and 68 offline comparisons. Configured
membership now covers install, ci, prune, rebuild and dedupe. The tests
check sibling preservation, root overrides and lifecycle selection.

[Windows at d6e7c2e2](https://github.com/mkusaka/modpkg/actions/runs/52276077026/job/161664577980)
passed all 4,448 Nextest cases, both mapped compile-fail doctests and 20
stale-lease takeover repetitions. The macOS job at this revision was
cancelled before starting. The aggregate mapping check did not run.

[Linux at d6e7c2e2](https://github.com/mkusaka/modpkg/actions/runs/52276077026/job/161664577897)
passed 4,668 Nextest cases, including the dry-run identity exchange and
the extracted-cache limit, as well as both mapped compile-fail doctests.
The separate config comparison failed on save-prefix ordering.
[Workspace checks at af1e3493](https://github.com/mkusaka/modpkg/actions/runs/52277535256/job/161669392152)
matched seven npm inspection variants and all 68 complete offline trees.

Global removal now plans all requested targets before retiring any path.
The command comparison covers a dry run, removal with a nested dependency
and a repeated removal. [The first comparison](https://github.com/mkusaka/modpkg/actions/runs/52279447125/job/161676316226)
matched removal counts but reported the nested dependency before its
parent. [The corrected traversal](https://github.com/mkusaka/modpkg/actions/runs/52280527139/job/161679435832)
matched npm's JSON values and array order on 114bd160.

[The 44833f9a workspace run](https://github.com/mkusaka/modpkg/actions/runs/52276357770/job/161666349932)
passed 108 focused tests and 68 offline tree comparisons, including
disabled workspace conflicts. [All three project jobs](https://github.com/mkusaka/modpkg/actions/runs/52276357759)
passed on the same revision.

[Command parity at d6e7c2e2](https://github.com/mkusaka/modpkg/actions/runs/52276077043/job/161665287043)
confirmed both complete global update prefixes, the publish preview
exchange with a synthetic issuer, offline refusal and manifest registry
isolation. The CLI matched 191 option definitions, 1,404 prefixes, 40
shorthands, 2,025 boolean combinations and 207 config command pairs.
The config comparison failed because save-prefix appeared at a different
position in an ordered list of 190 fields.

[Workspace parity at d6e7c2e2](https://github.com/mkusaka/modpkg/actions/runs/52276077010/job/161665004391)
passed all 68 offline tree comparisons and both lockfile checks. This
includes disabled workspace prune with and without development packages,
retaining npm's hidden records even after the links were removed.

[The oversized cache test at e619a26e](https://github.com/mkusaka/modpkg/actions/runs/52274109290/job/161658001673)
wrote 34,603,008 bytes per trial instead of 69,206,016. The Linux median
fell from 24.80 to 13.44 ms. This measures the 33 MiB fixture only.

[Linux at e619a26e](https://github.com/mkusaka/modpkg/actions/runs/52274109218/job/161658001761)
passed all 4,658 Nextest cases, both mapped compile-fail doctests and
the 63-case comparison group. The separate npm command comparison failed
on the INI type assertion, corrected in a later revision. The Linux run
matched 4,713 of the then 4,720 literal mappings by test name and 3,219
of 3,255 dynamic cases. Cross-platform reconciliation is still required.

[Focused Linux tests at d92f2592](https://github.com/mkusaka/modpkg/actions/runs/52274551722/job/161660015600)
passed the global leaf script, rollback and unreviewed policy checks,
four npm/mod cache producer-consumer combinations and usage checks for
68 commands, 56 aliases and 11 subcommands. The same job failed on
disabled workspace prune, global update file retention and INI literals.

[Linux at 354e0ac9](https://github.com/mkusaka/modpkg/actions/runs/52271986920)
matched 87 pinned projects for ci, install and ci --omit=dev with scripts
disabled. Each of the 261 rows matched the earlier run at 3acf2491,
including full installation digests for 2,880,906 entries, 261 public
lockfiles and 256 hidden lockfiles. Five pairs had no hidden file on
either side. This does not establish lifecycle or workspace prune parity.

[Disabled workspace prune at d92f2592](https://github.com/mkusaka/modpkg/actions/runs/52274551749/job/161660905572)
failed on the workspace link itself. Validate the exact target at the
final slot while continuing to reject every symlinked ancestor. Both
new prune comparisons passed on d6e7c2e2.

[The 6489aecf inventory](https://github.com/mkusaka/modpkg/actions/runs/52275592776/job/161662918238)
verified 4,721 literal mappings, 9 differences and 3,255 dynamic cases
across 305 sites. The count measures coverage of the source index.
Execution evidence is collected separately.

[Workspace flags at e619a26e](https://github.com/mkusaka/modpkg/actions/runs/52274109362/job/161658079360)
matched all 66 offline installations including both lockfiles. The two
additional disabled-workspace prune probes observed npm only at this
revision. Their differential checks were added in d92f2592.

[Arborist before](https://github.com/mkusaka/modpkg/actions/runs/52274109250/job/161658001026)
and [after sharing immutable lock data](https://github.com/mkusaka/modpkg/actions/runs/52274551741/job/161659492165)
passed the replay checks. Strict validation requested 7,706,380 versus
4,279,703 bytes for a matching tree and 10,557,728 versus 7,997,200 for
an edited tree. These totals count allocation requests, not peak RSS.

[macOS at 3053d48b](https://github.com/mkusaka/modpkg/actions/runs/52270133484/job/161644782184)
passed 4,549 of 4,550 tests and both mapped compile-fail doctests.
The remaining failure matches Windows. The staged source metadata change
passed on Windows at d6e7c2e2. The macOS run at d92f2592 passed that
case but still failed two disabled-workspace prune cases.

[The command comparison](https://github.com/mkusaka/modpkg/actions/runs/52268717868/job/161640061316)
exposed a source-dependent type difference. npm decodes true, false and
null in INI files even in string settings. Check file and command-line
inputs separately, including quoted INI values. Keep running independent
config checks after a failure and fail the suite if any comparison differs.

[Real projects at 354e0ac9](https://github.com/mkusaka/modpkg/actions/runs/52271986954)
passed all three jobs. Both runners passed 128 checkout tests and 27 lowdb
tests. The Homebridge template passed lint, build and local registration.
[Archive and lifecycle checks](https://github.com/mkusaka/modpkg/actions/runs/52271986863/job/161650998392)
also passed, including all twelve USTAR, GNU and PAX format, compression
and umask combinations.

[Windows at 3053d48b](https://github.com/mkusaka/modpkg/actions/runs/52270133484/job/161644782204)
passed the six earlier failures. Of 4,421 Nextest cases, one new global
leaf script test failed. The staged rebuild needs the resolver's integrity
records to apply script policy. The fix requires a new run.

[The Arborist replay](https://github.com/mkusaka/modpkg/actions/runs/52271986853/job/161650998252)
checked public and hidden lock bytes and the graph after changing metadata
allocation. Median peak RSS on 10,129 nodes moved from 69,192 to 55,940 KiB
across separate hosts. See [measurement details](tools/optimization-bench.md).

[Workspace comparison at 9921c1ac](https://github.com/mkusaka/modpkg/actions/runs/52268717838/job/161640060745)
matched 64 complete offline trees and both lockfiles, including the
selected beta workspace prune with dev dependencies omitted.

[Linux release listing baseline](https://github.com/mkusaka/modpkg/actions/runs/52267336968/job/161635475132)
and [the optimized run](https://github.com/mkusaka/modpkg/actions/runs/52268717799/job/161640060770)
matched the npm name and version trees. Path operations fell from 1,832
to 1,192 for 128 flat packages and from 2,440 to 1,768 for 160 packages
with nesting. Seven-run medians moved from 5.36 to 4.13 ms and 6.87 to
5.11 ms respectively. The runs used different hosts.

[Windows shim checks at 34f9a818](https://github.com/mkusaka/modpkg/actions/runs/52267677300/job/161636588481)
passed all six cases. [The Linux command job](https://github.com/mkusaka/modpkg/actions/runs/52267677333/job/161636588593)
matched 165 config command pairs, including deprecated option notices.
The overall job still failed on the two checks described below.

[macOS at 9921c1ac](https://github.com/mkusaka/modpkg/actions/runs/52268717881/job/161640061992)
passed 4,535 of 4,539 Nextest cases. The four failures are also among the
Windows failures below. Both global leaf refresh tests passed without scripts.

[Linux at 232a5447](https://github.com/mkusaka/modpkg/actions/runs/52267109195/job/161634722848)
matched 191 definitions, 1,404 option prefixes, 40 shorthands, 2,025
boolean combinations, 148 config command pairs and 30 resolved paths.
For a direct tarball URL, each CLI populated a fresh cache. Both CLIs
installed offline from isolated copies of each cache. All four runs
matched file contents, modes and public and hidden locks. The job still
failed on the moved prune test path and a stale binary diff expectation
despite identical stdout and stderr. Both fixes need a fresh check.

[Windows at 3caba21f](https://github.com/mkusaka/modpkg/actions/runs/52267336874/job/161635475825)
passed 4,395 of 4,401 Nextest cases. The six failures concern node-gyp
paths in lifecycle scripts and Windows normalization of user and global
config paths. These cases require a new Windows run.

[Signed fixture checks](https://github.com/mkusaka/modpkg/actions/runs/52267109195/job/161634723254)
passed with the optional `sigstore-tuf` feature. The direct HTTPS publish
path requires explicit identity and issuer policy for signing or verifying
supplied provenance. This does not demonstrate live publication or
automatic identity selection.

[Inventory at 3053d48b](https://github.com/mkusaka/modpkg/actions/runs/52270133537/job/161644782154)
checks literal and dynamic registrations, parent suites, module calls and
standalone assertions against pinned sources. At that revision, ten literal
differences had regression tests and did not count as equivalent. A green
inventory establishes that targets exist. The separate Rust matrix requires
all selectors for each group to pass together on at least one operating system.

[Linux at e12b25fa](https://github.com/mkusaka/modpkg/actions/runs/52260730798/job/161613652804)
passed 4,568 Nextest cases, 63 pinned CLI checks and the two mapped
compile-fail examples. The same launcher failure occurred on Linux and Windows.
[Windows at e12b25fa](https://github.com/mkusaka/modpkg/actions/runs/52260730798/job/161613652472)
passed 4,360 Nextest cases, the 20 repeated lock takeovers and both mapped
compile-fail doctests. The package smoke test then failed on the launcher
environment. [The revised Linux smoke check](https://github.com/mkusaka/modpkg/actions/runs/52261335189/job/161615677172)
verifies the Node version and inherited keys without logging their values.
[Windows at 8445c1a8](https://github.com/mkusaka/modpkg/actions/runs/52262968362/job/161621111040)
passed the corrected package smoke check. Two separate Nextest failures
remained in that run, covering log retention and the diff shorthand.

[The command comparison at 2838f4c5](https://github.com/mkusaka/modpkg/actions/runs/52265106565/job/161628101883)
matched usage for all 68 canonical commands, 56 aliases and 11 stage and
trust subcommands before the native guidance, allowing the executable
name to change. It checked routing for 503 spellings including
56 aliases and 64 ambiguous inputs. This does not establish runtime parity
for every command and option.

## Real projects

[Linux on a8aed9f0](https://github.com/mkusaka/modpkg/actions/runs/52435917746)
matched all 261 rows before changing the snapshot reader. Each snapshot
now reuses one 256 KiB buffer and constructs relative prefixes once per
directory. A local Python 3.12 comparison used 120 packages split evenly
between the root and a workspace. Each package contained 50 small files
(0 to 1,225 bytes), a 524,289-byte file and a relative symlink. All 6,365
entries matched across seven alternating pairs and two concurrent reads.
Median snapshot time changed from 5,979 to 1,517 ms on the local sandbox.
These figures exclude installation and hosted runner queue time.
[After the change on 67df3400](https://github.com/mkusaka/modpkg/actions/runs/52438117859),
all 261 comparison rows were identical, including 256 hidden lock
digests and five mutual absences. Comparison intervals by shard were
258, 179, 210 and 198 seconds, versus 436, 418, 151 and 313 seconds
on a8aed9f0. One shard took longer and the runner start times differed.
The shorter maximum interval does not establish an end-to-end CI speedup.
[Windows and macOS on 67df3400](https://github.com/mkusaka/modpkg/actions/runs/52438117815)
retained all nine rows per host from [a8aed9f0](https://github.com/mkusaka/modpkg/actions/runs/52435917745)
after excluding only commit and run IDs. Replay time changed from 111.6
to 70.1 seconds on macOS and from 837.0 to 950.6 seconds on Windows.
The platform replay now logs each client's elapsed time, the combined
snapshot time and total per mode on stderr, separate from the JSON records.

A follow-up traversal uses directory entries and carries relative prefixes
instead of rebuilding them for each directory. It still checks Windows
modes with lstat and never descends through directory symlinks. Using the
same 6,365-entry local fixture, all 15 alternating pairs and two concurrent
reads matched. Median time changed from 195.0 to 143.1 ms. Compare only
within this run, as local filesystem timings vary between runs.

[Linux on fd3f4cee](https://github.com/mkusaka/modpkg/actions/runs/52424630272)
matched all 261 rows from b1fdda27, including both locks, across
2,548,277 files, 326,645 directories and 5,984 symlinks. Five hidden
locks were absent on both sides. All 261 timing records matched their
project and mode. Socket.IO took 323 seconds across the three modes,
including 250 seconds for ci. [Both platform jobs](https://github.com/mkusaka/modpkg/actions/runs/52424630262)
matched nine rows each. [All four project builds](https://github.com/mkusaka/modpkg/actions/runs/52424630339)
passed. The two-worker smoke check now schedules npm/cli before Axios
and jQuery. It finished last in each mode on both fd3f4cee and b1fdda27.
The serial order and the four corpus groups are unchanged.

[Linux on b1fdda27](https://github.com/mkusaka/modpkg/actions/runs/52418924105)
matched all 261 result rows from ce944c19, including the complete tree
and both lock digests. The four intervals took 439, 341, 229 and 399 s.
The longest interval exceeded the earlier 392 s reference, so the earlier
282 s result alone cannot establish a repeatable reduction. Shard jobs
now emit a separate duration per project and mode on stderr, covering
source setup, both installs and snapshot comparison. Thread queue time
is excluded. The JSON result rows are unchanged.

[Windows on b1fdda27](https://github.com/mkusaka/modpkg/actions/runs/52418924139/job/162149578314)
matched eight of nine rows. [macOS](https://github.com/mkusaka/modpkg/actions/runs/52418924139/job/162149578803)
matched all nine in 88.7 seconds. The pinned Windows npm process timed out after
360 seconds on jQuery's first ci. Windows
now allows 600 seconds per client, within the 45-minute job limit.
The two-worker replay starts jQuery first and retains pin order in its
output. [Windows on fd3f4cee](https://github.com/mkusaka/modpkg/actions/runs/52424630262/job/162168922619)
matched all nine rows in 808.7 seconds, including 20,772 files in jQuery ci.
The other eight retained their tree and public and hidden lock digests.
[All four project builds](https://github.com/mkusaka/modpkg/actions/runs/52418924095)
passed separately on b1fdda27.

[Two workers on 2d097bbf](https://github.com/mkusaka/modpkg/actions/runs/52412794767)
matched all 18 [serial results on ce944c19](https://github.com/mkusaka/modpkg/actions/runs/52410682339)
after omitting only the run ID and commit. Each OS compared lowdb,
checkout and jQuery in three modes. From the platform command to the
last row or replay timer, macOS took about 136 s then 96 s and Windows
took about 863 s then 686 s. These are single observations with different
runners and isolated project caches. Queue and build time are excluded.

[Linux on ce944c19](https://github.com/mkusaka/modpkg/actions/runs/52410682285)
matched npm 12.2.3 for all 87 projects under ci, install and ci --omit=dev.
All 261 rows, including tree and lock digests, were identical to
[9421f17c](https://github.com/mkusaka/modpkg/actions/runs/52407657324).
All public locks matched. Of the 261 hidden locks, 256 matched and five
were absent on both sides under omission.
[All four builds and test suites](https://github.com/mkusaka/modpkg/actions/runs/52410682263)
and [workspace flags](https://github.com/mkusaka/modpkg/actions/runs/52410682319)
also passed on ce944c19.

With 24, 24, 15 and 24 pins, the four comparison intervals took 219,
223, 282 and 237 seconds. The longest interval on 9421f17c was 392 s.
Each interval runs from the first ci marker to the last production
result and excludes the build and queue. Network and host variation
affect these observations. Both runs used two workers per shard.

[Linux projects on bcfa5f32](https://github.com/mkusaka/modpkg/actions/runs/52386628205)
matched 62,452 installation entries, public locks and hidden locks with
npm 12.2.3. Checkout and labeler built and passed 128 and 130 Jest tests,
respectively. Lowdb passed 27 Node tests. The Homebridge template passed
lint, build, output digest comparison and synthetic plugin registration.
The [workspace run](https://github.com/mkusaka/modpkg/actions/runs/52386628030/job/162040401668)
also matched 206 offline trees and both locks, including 96 combinations
of shared cycles, omission and unsupported OS or engine constraints.

[Linux at 3acf2491](https://github.com/mkusaka/modpkg/actions/runs/52263582791)
repeated the 87 projects and all 261 conditions. All 2,880,906 entries and
261 public locks matched, with 256 matching hidden locks and five absent
on both sides. Every recorded row matched e12b25fa.

[Project runs at 3acf2491](https://github.com/mkusaka/modpkg/actions/runs/52263582790)
passed for actions/checkout, typicode/lowdb and the Homebridge plugin
template. [Workspace dependency flags](https://github.com/mkusaka/modpkg/actions/runs/52263582843)
and [ideal-tree replay](https://github.com/mkusaka/modpkg/actions/runs/52263582855)
passed at the same revision.

[Linux at e12b25fa](https://github.com/mkusaka/modpkg/actions/runs/52260730967)
matched all 261 rows of the earlier f5cee718 run, including the per-tree
digests, public locks and hidden locks. This covers 2,880,906 entries in
87 projects with lifecycle scripts disabled.

[Linux comparison on f5cee718](https://github.com/mkusaka/modpkg/actions/runs/52258371030)
repeated the 87 projects, 261 conditions and 2,880,906 entries after
the hidden header fix. All rows matched the 2adb3ee6 run, including
256 present hidden locks and five absent on both sides.
[Project builds and tests](https://github.com/mkusaka/modpkg/actions/runs/52258371037)
also passed on this revision.

[Linux comparison at 2adb3ee6](https://github.com/mkusaka/modpkg/actions/runs/52255311614)
matched npm on 87 projects in 261 script-disabled runs. The four shards
checked 2,880,906 entries, 261 public lockfiles and 256 hidden lockfiles.
Both installers omitted the hidden lock in the other five runs. Every
per-project result row matched the earlier 53249a80 baseline.

[Linux at 574a761](https://github.com/mkusaka/modpkg/actions/runs/52238601030/job/161542638118)
passed 4,253 Nextest tests, 63 CLI oracle tests, the edge comparison,
Clippy, doctests and CLI differential checks. This includes the absolute
root warning, the linked lock layout and all three shim byte comparisons.
The [workspace selection tests on 55686f0](https://github.com/mkusaka/modpkg/actions/runs/52239730880/job/161546232112)
passed all four controls.

[Windows release on 5fd6307](https://github.com/mkusaka/modpkg/actions/runs/52236213952/job/161534988603)
ran three paired script-disabled trials per case. Median wall times in
milliseconds (mod, npm) were lowdb offline (979, 6,874), empty (645, 8,653),
actions/checkout offline (8,526, 94,628) and empty (10,331, 105,080).
The empty lowdb run being faster than the offline run illustrates why these
samples should not be used to estimate the effect of caching.

[All three project builds on 9892fa8](https://github.com/mkusaka/modpkg/actions/runs/52239058083)
passed. The [Arborist replay](https://github.com/mkusaka/modpkg/actions/runs/52239057994/job/161544091671)
passed both linked-name projections and all four full updated trees.
The release-age report tests use a supplied repair plan and cover exact
window boundaries, named exclusions and aliases without querying a registry.

[Linux on 9a965ff](https://github.com/mkusaka/modpkg/actions/runs/52237588433/job/161539385815)
passed 4,240 of 4,242 tests. All six explicit publication fixtures passed
over loopback HTTPS. The two failures were a relative warning path and
the layout of dependencies inherited from a v1 linked lock. [The linked
fixture on 03c115d](https://github.com/mkusaka/modpkg/actions/runs/52238412836/job/161542044878)
subsequently matched the full upstream snapshot. The worker
limit, inflight, pool, verified buffer and CLI differential checks passed.

[Linux at 5fd6307](https://github.com/mkusaka/modpkg/actions/runs/52236214065/job/161534988950)
passed 4,221 Nextest cases, the 63 additional CLI oracle cases, the
Arborist edge oracle, doctests, Clippy and the differential CLI suite.
The [four installation shards](https://github.com/mkusaka/modpkg/actions/runs/52236213964)
all passed. [Windows at 5fd6307](https://github.com/mkusaka/modpkg/actions/runs/52236214065/job/161534988471)
passed 4,101 tests. The macOS job was canceled and the combined coverage
job was skipped. The 24-archive worker probe measured peak pending requests of
1, 2, 4, 16 and 16 at requested limits of 1, 2, 4, 16 and 32. The default
peaked at 8. A single trial with 10 ms loopback delay checks concurrency
and the cap, not a throughput improvement.

[The 143-node NYC update replay on c9451fa](https://github.com/mkusaka/modpkg/actions/runs/52237695692/job/161539735173)
passed alongside the 371, 349 and 472 node comparisons. It tests placement for an explicit update plan against
upstream tree snapshots. End-to-end selection of that plan from registry
reports remains outside the evidence from this fixture.

[Linux x86-64 release profile on 5fd6307](https://github.com/mkusaka/modpkg/actions/runs/52236213952/job/161534988387)
measured three paired `ci` trials per input with lifecycle scripts disabled.
Median wall times in milliseconds for mod and npm 12.2.3 respectively were
229 and 638 offline, 312 and 954 empty-cache for lowdb. For actions/checkout
they were 502 and 2,662 offline, 1,815 and 4,043 empty-cache. These timings
describe two pinned inputs on one runner, including network time for cold runs.

[Linux on 8f211f4](https://github.com/mkusaka/modpkg/actions/runs/52234769002)
and [4b9f813](https://github.com/mkusaka/modpkg/actions/runs/52233998396)
each matched all 261 conditions across 87 projects, including 2,880,906
entries, 261 public locks, 256 hidden locks and five paired absences.
The rows were identical to c07483d. Scripts were disabled for that matrix.
[Project builds on 5fd6307](https://github.com/mkusaka/modpkg/actions/runs/52236214040)
passed for actions/checkout, lowdb and the Homebridge plugin template.

[Linux on f5e7614](https://github.com/mkusaka/modpkg/actions/runs/52235515301/job/161532809962)
passed 4,208 Nextest tests, 63 additional CLI oracle tests and the loopback
mutual TLS check. The separate command comparison failed on funding selection.
The engine listener test exercises the JavaScript bootstrap from Rust. Only
the packaged Node entry point needs these listeners.

### Cross-platform mapping evidence on 612971e

[Stable Cargo and Nextest](https://github.com/mkusaka/modpkg/actions/runs/52224348622)
passed 4,024 tests on Linux, 4,022 on macOS and 3,903 on Windows.
The combined job found a passing selector on at least one platform for
4,544 literal cases, 3,107 generated cases and 187 parent assertions.
Two more literal cases use compile-fail doctests. A selector can cover
multiple inputs. It does not report individual loop iterations.

[Linux corpus on 16ef953](https://github.com/mkusaka/modpkg/actions/runs/52227612192)
matched 2,880,906 entries across 87 projects and three scripts-disabled
commands per project. All 261 public locks and 256 present hidden locks
matched byte for byte. Both tools omitted the hidden lock on the other
five production runs. [Repeating all three modes on bd411a3](https://github.com/mkusaka/modpkg/actions/runs/52228991192)
produced the same 261 result rows, including every tree and lock digest.
[The c07483d comparison](https://github.com/mkusaka/modpkg/actions/runs/52231057010)
reproduced all 261 rows again.
These comparisons cover paths, entry types, modes,
file contents and link targets, excluding ownership and timestamps.

### Local archive cache boundaries

Local cache additions use an npm index key after validating the archive.
Only in-project regular files without symlink components are supported.
Unlike npm, a malformed archive cannot replace a previous valid entry.
Registry aliases use the target name for both the packument and tarball.


### Workspace dedupe and missing lock recovery on 84e14f9

[Linux](https://github.com/mkusaka/modpkg/actions/runs/52221501836/job/161488259651)
passed 4,024 Nextest tests with zero skips and reran 46 with npm available.
The workspace fixture compared find-dupes and dedupe for one member
against npm 12.2.3. Preview preserved the original installation. After
dedupe the public lock reflected the global ideal tree, while the installed
tree and hidden lock retained the sibling member's copy. Reports normalize
only the temporary directory prefix. Lock comparisons use raw bytes.

The filtered prune comparison passed with both stale and missing hidden
locks. When rebuilding an absent cache from a public lock, mismatched
package identities or workspace targets prevent publication. These tests
do not establish parity for every broken lock or workspace layout.

### Filtered prune on b8ff3f5

[Linux](https://github.com/mkusaka/modpkg/actions/runs/52219691354/job/161482455558)
passed 4,018 Nextest tests without skips and reran 46 with npm available.
The offline prune fixture removes an extraneous child of member a.
The root and member b keep their own extraneous children, including
their version and extraneous flag in the hidden lock. Both locks,
workspace links and all installed entries matched npm. A separate dry-run
test compared the entire JSON report, including removed names, versions,
absolute paths and funding. [All 261 installations](https://github.com/mkusaka/modpkg/actions/runs/52219691454)
matched npm with identical tree and lock digests to 5b4ef39.
The formatting check reported three files.

### Placement and request tests

[Linux on 2ec3731](https://github.com/mkusaka/modpkg/actions/runs/52217635475/job/161475864866)
checked install, explicit deduplication and offline replay against npm 12.2.3.
A second copy of the six-package fixture uses an exact named install
instead of dedupe. Both paths remove three private nodes and keep the
shared dependency. Each step compares installed files and both lockfiles
without normalizing their bytes. The scope of automatic branch pruning is
ordinary registry dependencies with validated incoming and outgoing edges.
Workspaces, overrides, links and incomplete graphs need separate handling.

The dependency closure uses the pinned gatherDepSet fixed point. After
discovery, excluding a package can give each of its dependencies a new
dependent outside the set. A work list propagates those exclusions
before one ordered compaction. The Rust comparison checks all 32 initial
sets and four edge filters on a cyclic graph. For a reversed chain of
128 nodes the reference makes 8,256 candidate visits during pruning.
The new implementation scans the 128 candidates once, then processes 128
exclusions. The test also checks 255 total filter calls including discovery.
These are algorithmic counts, not end-to-end latency measurements.

[Linux on 37ddecc](https://github.com/mkusaka/modpkg/actions/runs/52214644527/job/161466287372)
passed 3,999 Nextest tests and 43 tests with the npm oracle available,
including forced color for failed workspace lifecycle hooks. A direct
replacement test checks the candidate version from place-dep.js line 503.
The earlier snapshot predates the leaf audit replacement helper and the
private branch removal tests. Other report-driven graph changes remain open.

### Results on 5b4ef39

[Linux](https://github.com/mkusaka/modpkg/actions/runs/52211686750/job/161456852705)
passed 3,991 Nextest tests without skips, then 41 in the subset with npm
available. [Windows and macOS](https://github.com/mkusaka/modpkg/actions/runs/52211686750)
passed 3,874 and 3,989 Nextest tests. All 187 mapped parent calls had passing Rust targets. The
[project jobs](https://github.com/mkusaka/modpkg/actions/runs/52211686714)
passed. All 261 [Linux corpus](https://github.com/mkusaka/modpkg/actions/runs/52211686643)
comparisons matched npm with unchanged digests since b4fc4fa. The format
check reported two test files.

The Linux interoperability check additionally compared 3,405 entries
across eight installs including hidden locks. It checks modes, directory
presence, symlink targets and file lengths and SHA-256 digests, without
following links. These are repeated observations, not unique files.

| Comparison | Entries per install |
| --- | ---: |
| React and TypeScript, incremental and clean | 245 each |
| npm ci offline after mod added is-number | 250 |
| Express and Vite, clean and incremental | 970 each |
| Express with fresh resolution and seeded cache | 711 |
| Public metadata seed and lock-free npm replay | 7 each |

### Results on b4fc4fa

[Linux and Windows](https://github.com/mkusaka/modpkg/actions/runs/52210655927)
passed 3,987 and 3,870 Nextest tests, including archive-only metadata
preparation and scoped cache listing. macOS was cancelled before execution.
All 261 [Linux comparisons](https://github.com/mkusaka/modpkg/actions/runs/52210655899)
matched npm.

### Results on 870ac90

[Linux](https://github.com/mkusaka/modpkg/actions/runs/52208847606/job/161447659041)
passed 3,986 Nextest tests with no skips and reran 39 tests with the npm
oracle available. Direct comparisons cover scoped cache keys and workspace
script color flags. The [project jobs](https://github.com/mkusaka/modpkg/actions/runs/52208847706)
matched 50,999 entries and passed checkout's 128 tests, lowdb's 27 tests
and the Homebridge build and registration check. The [Linux corpus](https://github.com/mkusaka/modpkg/actions/runs/52208847722)
matched npm on 261 installations with unchanged tree and lock digests
from b4a87ef. [Windows and macOS](https://github.com/mkusaka/modpkg/actions/runs/52208847606)
passed 3,869 and 3,984 Nextest tests respectively. Formatting reported four files.

### Results on 49d3edb

[Linux and Windows](https://github.com/mkusaka/modpkg/actions/runs/52206492635)
passed 3,981 and 3,864 Nextest tests respectively with no skips, including
profile request bodies, unpublish error precedence and section 5 help.
Windows also passed all five native launcher tests across cmd, Windows
PowerShell, pwsh and two Git Bash paths. The parent call check observed
187 of 187 mappings on Linux and 176 on Windows.

### Results on b4a87ef

[Linux and Windows](https://github.com/mkusaka/modpkg/actions/runs/52204521630)
passed 3,980 and 3,858 Nextest tests respectively, with no skips. Formatting,
Clippy and doctests passed. The [inventory](https://github.com/mkusaka/modpkg/actions/runs/52204521723)
passed. All 261 [Linux comparisons](https://github.com/mkusaka/modpkg/actions/runs/52204521703)
matched npm. All tree and lock digests also matched the previous baseline.
[Windows and macOS](https://github.com/mkusaka/modpkg/actions/runs/52204521715)
matched 82,974 and 82,572 entries respectively in nine comparisons each.
Each platform had seven matching hidden locks and two matching absences.

### Results on 227e918

[Linux](https://github.com/mkusaka/modpkg/actions/runs/52202846599/job/161428415820)
passed 3,980 Nextest tests and [Windows](https://github.com/mkusaka/modpkg/actions/runs/52202846599/job/161428416411)
passed 3,858 with zero skips in each complete run. Both matched two
compile-fail mappings to passing doctests and checked command timings.
The additional 20 Windows takeover trials passed. The Linux cache handoff
test also passed after accounting for Date, Age and expired responses.
The [full corpus](https://github.com/mkusaka/modpkg/actions/runs/52202846563)
matched 2,880,906 entries, 261 public locks and 256 existing hidden locks.
[All three project jobs](https://github.com/mkusaka/modpkg/actions/runs/52202846580)
succeeded. The format check reported four files.

### Follow-up compatibility checks

[Linux at 9285faf](https://github.com/mkusaka/modpkg/actions/runs/52201067157/job/161422731433)
passed 3,972 tests. Both locks and installed contents matched through
ci, named update and offline ci for six single-owner and three shared
peer configurations. npm installed a range without a lock using a copy
of mod's cache on a public loopback registry. This requires eligible
public JSON and a previously absent npm bucket. The full
[87-project corpus](https://github.com/mkusaka/modpkg/actions/runs/52201067228)
passed separately. The format check reported one file.

[Windows at a660e57](https://github.com/mkusaka/modpkg/actions/runs/52199864698/job/161418935186)
passed 3,848 tests and twenty additional stale-lease takeover trials after
a contention failure at 41d8021. The retry tests check replacement and
persistent errors separately. These trials do not exclude other races.

### Cross-platform test evidence at af97683

[Linux at af97683](https://github.com/mkusaka/modpkg/actions/runs/52198576345/job/161414816837)
passed 3,964 Nextest tests without skips. The name join matched 4,539
of 4,546 mapped literal sites, 3,099 of 3,107 mapped dynamic cases and
all 186 mapped parent calls. Two literal targets are compile-fail examples
checked by rustdoc, and the remaining unmatched names are Windows tests.
The [Windows job](https://github.com/mkusaka/modpkg/actions/runs/52198576345/job/161414816814)
passed all 3,842 tests. Its log confirms native_absolute_keys,
windows_without_git_bash, permissions_windows, powershell_executes_inferred_commands
and the windows package-argument matrix. Linux rustdoc passed the negative
examples at shrinkwrap/edit.rs line 18 and ssri/src/lib.rs line 54.
Together the two jobs account for every mapped target at this revision.
[macOS](https://github.com/mkusaka/modpkg/actions/runs/52198576345/job/161414816508)
also passed its 3,962 tests with zero skips.
This excludes unported inputs and does not measure assertion-level coverage.

| Mapped entries | Linux Nextest | Windows Nextest | Combined with rustdoc |
| --- | ---: | ---: | ---: |
| Literal | 4,539 | 4,459 | 4,546 |
| Dynamic | 3,099 | 3,035 | 3,107 |
| Parent call | 186 | 175 | 186 |

The [full corpus](https://github.com/mkusaka/modpkg/actions/runs/52198576315)
matched 261 runs and the [three projects](https://github.com/mkusaka/modpkg/actions/runs/52198576327)
passed. The six named peer updates matched npm through offline replay.
Cache handoff used independent copies, including a stale private pointer
and npm replay using content digests only. Without the lock, npm still
needs its own metadata index.

### Verification after the workspace and placement changes

At 2cf8d54, [Linux](https://github.com/mkusaka/modpkg/actions/runs/52194964955/job/161403173987)
and [Windows](https://github.com/mkusaka/modpkg/actions/runs/52194964955/job/161403173957)
passed 3,947 and 3,825 tests respectively. Linux compared four workspace
hook outputs with and without ignore-scripts, including argument forwarding.
All three smoke comparisons passed with shared archives. The separate
[87-project comparison](https://github.com/mkusaka/modpkg/actions/runs/52194965005)
matched 261 installations. The macOS Rust job was cancelled.

[Windows at 58fd5fe](https://github.com/mkusaka/modpkg/actions/runs/52193371280/job/161398089630)
passed all 3,824 Nextest cases with zero skips, Clippy, doctests and the
packaged launcher checks. The separate format job reported two files.
[Linux at 58fd5fe](https://github.com/mkusaka/modpkg/actions/runs/52193371280/job/161398089399)
passed 3,946 tests with zero skips and [the full corpus](https://github.com/mkusaka/modpkg/actions/runs/52193371206)
matched all 261 installations. The macOS job was cancelled.
[Inventory at 58fd5fe](https://github.com/mkusaka/modpkg/actions/runs/52193371367)
validated 185 parent calls and 3,107 dynamic cases. These are mappings,
not additional Nextest counts.

[Linux at edbf808](https://github.com/mkusaka/modpkg/actions/runs/52190870444/job/161390038901)
passed 3,920 tests. A second download of the npm CLI archive timed out
during the production comparison, so that job failed. The separate
[full Linux corpus](https://github.com/mkusaka/modpkg/actions/runs/52190870362)
matched all 261 runs. The Rust workflow now uses one revision-checked
archive per repository across its three modes with fresh extractions.

### Same-revision verification at f2011e4

All five workflows completed successfully at [f2011e4](https://github.com/mkusaka/modpkg/commit/f2011e44a295d0720d0d93db79ac69f53a8bd1c402337da6631f979c26a1fe76).
Use these counts only for that revision.

| Workflow | Observed result |
| --- | --- |
| [Rust](https://github.com/mkusaka/modpkg/actions/runs/52183221703) | Nextest passed 3,913 Linux, 3,911 macOS and 3,791 Windows tests with zero skips. Formatting, Clippy and doctests passed. |
| [Case inventory](https://github.com/mkusaka/modpkg/actions/runs/52183221785) | 4,546 of 4,730 literal sites mapped. The 184 remaining sites were in CLI (128), Arborist (43), registry fetch (7), pacote (4) and libnpmpublish (2). |
| [Linux corpus](https://github.com/mkusaka/modpkg/actions/runs/52183221743) | All 87 projects in each of three modes matched npm across 2,880,906 entries. All 261 public and 256 existing hidden locks matched. Five production installs had no node_modules on either side. Scripts were disabled. |
| [Platform corpus](https://github.com/mkusaka/modpkg/actions/runs/52183221771) | 18 Windows and macOS installs matched across 165,546 entries, with 14 hidden locks and four matching absences. Both plain and gzip archives passed. |
| [Real projects](https://github.com/mkusaka/modpkg/actions/runs/52183221700) | 50,999 entries matched. Checkout and lowdb ran install scripts and passed 128 and 27 tests respectively. Homebridge installed with scripts disabled, then passed lint, build and registration checks and matched all 12 output files. |

### Earlier runs

[Run 52181529573](https://github.com/mkusaka/modpkg/actions/runs/52181529573)
on 2d10958 passed 3,913 Linux and 3,791 Windows Nextest cases without
skips, including registry link installation and offline replay, missing
executable recovery and literal pkg operands. Linux passed the npm CLI
comparisons and all three real projects passed on the [preceding
revision](https://github.com/mkusaka/modpkg/actions/runs/52180681382).
Formatting needed corrections in two test files on 2d10958.

[Run 52179694314](https://github.com/mkusaka/modpkg/actions/runs/52179694314)
on b2740b9 matched the same 261 tree digests as dda345b. The release
profile also matched npm on Linux, Windows and macOS for the loopback
fixture with twelve names and three distinct archives.

[Linux corpus 52178662340](https://github.com/mkusaka/modpkg/actions/runs/52178662340)
on dda345b matched 87 projects in each of three modes. All 261 tree digests
also matched b2b495e. There were 256 identical hidden locks and five cases
without a node_modules directory on either side. The [Windows Rust job](https://github.com/mkusaka/modpkg/actions/runs/52178662354/job/161350618674)
passed all 3,772 Nextest tests, including the formerly failing linked
global prefix archive. The [Linux Rust job](https://github.com/mkusaka/modpkg/actions/runs/52178662354/job/161350618971)
passed all 3,892 Nextest tests without skips, the plain and gzip archive
matrix, and the shared dependency lifecycle comparisons. That revision
failed formatting.

[Platform comparison 52177913789](https://github.com/mkusaka/modpkg/actions/runs/52177913789)
on 91f1e3d matched npm 12.2.3 in nine Windows and nine macOS arm64 runs.
Each platform installed lowdb, actions/checkout and jquery with ci, install
and ci --omit=dev, with scripts disabled. Each had seven identical hidden
locks and two matching absences. This covers the seven earlier Windows
launcher mismatches. The [Linux Rust job](https://github.com/mkusaka/modpkg/actions/runs/52177913830/job/161348260554)
on the same commit passed all 3,890 Nextest tests without skips.

[Linux job 161345542519](https://github.com/mkusaka/modpkg/actions/runs/52177077545/job/161345542519)
on b2b495e passed all 3,879 Nextest tests without skips, Clippy, doctests,
the gzip extraction matrix, npm CLI comparisons, the frozen monorepo plan,
SBOM schemas, the semver differential suite, lock/cache interop and the
local CLI package smoke test. The formatting job failed on that revision.
Windows and macOS were cancelled for that run. This is a Linux baseline,
not evidence for the entire matrix or later changes.
The [same revision's Linux corpus](https://github.com/mkusaka/modpkg/actions/runs/52177077525)
matched all 261 installs, including all 256 hidden locks and the same five
production-mode absences.

[Linux release replay](https://github.com/mkusaka/modpkg/actions/runs/52177077646)
on b2b495e matched both pinned offline installation trees over one warmup
and three measured pairs. See [samples and conditions](tools/optimization-bench.md).
[Windows run 52175645141](https://github.com/mkusaka/modpkg/actions/runs/52175645141)
on bf6de14 failed seven of nine platform comparisons. The reported differing
paths were executable shims. No public or hidden lock differed.

[Run 52174381452](https://github.com/mkusaka/modpkg/actions/runs/52174381452)
on 87d9d8d repeated all 261 Linux comparisons with unchanged digests from
d7d0175. Entry counts were 1,279,575 (ci), 1,278,580 (install) and 322,751
(ci --omit=dev), with 256 matching hidden locks and five absent on both sides.

[Run 52175080828](https://github.com/mkusaka/modpkg/actions/runs/52175080828)
on 1382d8f matched tree and public and hidden lock digests for actions/checkout
(16,734 entries, 128 tests), lowdb (819 entries, 27 tests) and the Homebridge
plugin template (33,446 entries). The first two enabled installation scripts.
The template disabled installation scripts, passed lint and synthetic
registration, and produced identical hashes for all 12 build outputs.

[Run 52169588229](https://github.com/mkusaka/modpkg/actions/runs/52169588229)
on d7d0175 reproduced the tree, hidden and public lock digests of e795ee0
in 261 of 261 comparisons. The [script-enabled run on 22e7c0e](https://github.com/mkusaka/modpkg/actions/runs/52172761153)
passed both real project jobs. The separate [platform replay](tools/platform-corpus.md)
and [release benchmarks](tools/optimization-bench.md) run on harness changes or manual dispatch. Neither
workflow counts as evidence until its measurements have been reviewed.

[Run 52163461471](https://github.com/mkusaka/modpkg/actions/runs/52163461471)
on e795ee0 repeated all 261 successful comparisons. Every project and mode
had the same installation and hidden-lock digests as ed9877b. The separate
[lifecycle run](https://github.com/mkusaka/modpkg/actions/runs/52163461445)
matched 16,734 checkout entries and 819 lowdb entries and passed all 155 tests.

[Run 52159820716](https://github.com/mkusaka/modpkg/actions/runs/52159820716)
checked commit ed9877b across all 87 pinned projects. All 261 comparisons
matched, including 256 byte-identical hidden locks. The remaining five
production installs had no module tree on either side. The separate
[lifecycle run](https://github.com/mkusaka/modpkg/actions/runs/52159820734)
passed both builds and test suites at the same commit (128 checkout and 27 lowdb tests).
The 87-project Linux run compared 1,279,575 entries for ci, 1,278,580 for
install and 322,751 for ci --omit=dev. Every project and mode retained its
complete tree digest and hidden-lock digest from run 52157174518.


[Run 52100813246](https://github.com/mkusaka/modpkg/actions/runs/52100813246)
on 252d368 built actions/checkout and passed its 128 tests. The lowdb
checkout passed all 27 tests. Both installed from the pinned locks with
mod ci --ignore-scripts and ran tests through mod test.

The projects workflow now installs the same Git revision in separate
checkouts using npm and mod with lifecycle scripts enabled and HUSKY=0.
It compares the complete module trees, checks for tracked manifest and
lock changes, and compares project files outside node_modules and .git.
Both installations run the pinned project tests. For checkout, both run
the build and compare generated files before running tests. These
checks are separate from the 87-repository corpus.

[Run 52104680613](https://github.com/mkusaka/modpkg/actions/runs/52104680613)
on d95e7aa matched all 16,734 entries for actions/checkout and 819 for
typicode/lowdb with lifecycle scripts enabled. The build and all 128 tests
passed for actions/checkout. All 27 lowdb tests passed. Husky was disabled
in both checkouts, so these runs do not verify Git hook installation.

### Incremental Linux qualification on published revisions

On [b9fad802](https://github.com/mkusaka/modpkg/commit/b9fad8020bfc5353f2f5bd21de356115315453bdbc9dc70c23d7c8743ee9b9e8),
the unmodified [composite install and test checker](tools/install-test-parity.py)
matched the pinned npm 12.2.3 script targets, lifecycle environments and
locks. The [cache URL checker](tools/cache-url-parity.py) matched all four
npm/native cache-producer and offline-consumer combinations.
The [global-prefix checker](tools/global-prefix-parity.py) matched 90/90
named/all update cases in 45 graph fixtures, including the resulting
prefix trees. These gates are not substitutes for the entire CLI suite.
In this Linux environment the full general compatibility runner stopped
because the pinned npm control could not enumerate network interfaces;
the native result for that assertion was not measured.

The [18d69c49 tree](https://github.com/mkusaka/modpkg/commit/18d69c4936c50b6f427cdb77c5de63629d7d1b825f7f97c17c13fcb1c78469c9)
passed the pinned Ohm workspace check and build, and stable Rust formatting,
workspace build, all-target Clippy with warnings denied, workspace doctests
and 461 affected Nextest cases (four disjoint test selections, zero skips).
Against npm 12.2.3, the [pack file oracle](tools/pack-files-parity.py)
matched all 19 complete archive and process results, the cache report fixture
matched 12/12 after normalizing elapsed time only, and
[workspace flag comparisons](tools/workspace-flags.py) matched all 206
default cases, 64 joint-optional cases and 24 peer-alias cases. These are
scoped comparisons, not a complete cross-platform release qualification.

### Scoped qualification after f7db9a84

The following are incremental Linux qualifications on the linked source
revisions (pinned npm 12.2.3). The Rust counts are distinct executed
affected Nextest cases, with zero failures or skips; they are not a sum of
independent whole-workspace runs. Each listed local revision also passed
the pinned Ohm/stable workspace builds, formatting, all-target Clippy and
workspace doctests.

| Revision | Affected Rust cases | Actual scoped comparison |
| --- | ---: | --- |
| [92c86539](https://github.com/mkusaka/modpkg/commit/92c86539459df42c5f8e0c140092b89c2cd6f544a68a1694f36492465c82080b) | 435 | Clean lowdb omission kept all 749 existing unrelated files; the dirty README control differed, and a missing retired archive safely fell back to full materialization without retaining those identities. |
| [51296b9d](https://github.com/mkusaka/modpkg/commit/51296b9dd278e44df61193e7127fcc0771a0a2e289ee1f3eb3f5936a3af9e292) | 461 | Original legacy scope 50/50, SBOM variable-option scope 54/54, real project SBOM 24/24; seven broader legacy differences remained. |
| [3205e186](https://github.com/mkusaka/modpkg/commit/3205e1862c13b017ffc31f940a69b8c8bd63a4a7260c882754eb2a88d2f8ceb5) | 18 | The 54 shared-option SBOM cases passed; malformed and unknown option refusals remain separate. |
| [c2458d88](https://github.com/mkusaka/modpkg/commit/c2458d88b400a3a5af72262082ed0204c0f0a9def3f56b929d9b37ffaebe84ba) | 322 | Eight metadata replays, 16 request-scope observations and 36 archive controls; offline exec consumers made no requests. The lowdb clean retention case and the offline error output matched; the dirty control still differed. |
| [7b3ffc6e](https://github.com/mkusaka/modpkg/commit/7b3ffc6eeeada47db567fda71fa3488557416e33a78de708b00dbcf65c901c5c) | 442 | Git display 14/18 versus 7/18 before; four stale-pin refusals remain. Physical queries 55/56 versus 43/56; one full-response order difference remains. |
| [2f959c7c](https://github.com/mkusaka/modpkg/commit/2f959c7c4a3e683b9224a1ac6c5b644287a6a3cf18156557f3ec0e4188f9a08d) | 540 | Six cutoff comparisons, eight ordinary optional cases, two public scoped cases and three cache restoration generations; ten separate fail-closed native guards are not npm-equivalence cases. |
| [5b656858](https://github.com/mkusaka/modpkg/commit/5b6568587649fba7a46352a5acae8bdacbcd5a55a8fa48bc93cd134a02fe432e) | 398 | Genuine nested bundle provider comparisons improved from 8/12 to 12/12 for the full physical tree, both locks and action multiset; strict raw reports remained 4/12 because of order. |
| [022e4d59](https://github.com/mkusaka/modpkg/commit/022e4d59661c29e99e3b3f30d38d4dffa8a45b402563e35890b964484b958818) | 410 | Bundle flag comparisons improved from 21/30 to 27/30; three prior bundle/omission differences remained. The 12 genuine bundle layouts retained their previous raw report-order limitations. A separate 17-entry Eleventy Navigation install matched both locks. |
| [c7c8f643](https://github.com/mkusaka/modpkg/commit/c7c8f643cb6d36a5869bf083ca3179a7bdb22a5042942a70aa5ae60e0f892169) | 138 | Four matching frozen omitted-bundle cases improved from 0/4 to 4/4 without fetching or extracting payload; eight separate guards retained their previous refusal behavior. |
| [d1deb3d1](https://github.com/mkusaka/modpkg/commit/d1deb3d19fb8c5035c3bedd9b4c68ffd76112bf4d12e308fafc503dfbb358b10) | 455 | Real lowdb long JSON matched in all three cache states: natural, controlled valid and known stale. The 819 installed entries, both raw locks and live metadata were unchanged. |
| [9b256d14](https://github.com/mkusaka/modpkg/commit/9b256d1473da181c84379c117eff06e63532751a6bb7c8c4524909ea85ea32e4) | 431 | Fourteen enabled/omitted carrier cases and six typed failure cases passed their scoped checks, but only 7/20 matched the complete raw npm result. Five pack/dedupe actions, six trees, four boolean forms per client and three native guards passed; prior optional/scope/restore controls also passed. |
| [a384d4c8](https://github.com/mkusaka/modpkg/commit/a384d4c86acd52aaa089552496cb81436b92fbff9909794170bb0711cbf54bb2) | 34 | Test-only selected prune coverage: all four lock-only routes preserved live packages and links; four dry, two ordinary and two invalid controls passed their source-safety checks. Strict raw comparisons remained 6/12 (lock metadata/order differences); one repeated npm action order also varied. |

The complete [Linux hosted workspace run](https://github.com/mkusaka/modpkg/actions/runs/53010288438/job/164138127254)
on c7c8f643 passed all 6,135 independently enumerated test names in 654
declared binaries (645 nonempty and nine expected empty), with zero
failures or skips. The separately enabled local graph comparisons on the
same source exercised 371, 349, 472 and 143 nodes and 26 CycloneDX plus
16 SPDX schema snapshots with required-field negative controls. Four
same-revision authored project checks executed 285 tests per client
(checkout 128, lowdb 27, labeler 130); Homebridge separately matched
lint/build and 12 dist file digests. This does not qualify every upstream
case or every later revision.

For PERF-015, the d1deb3d1 comparison above is correctness evidence from
a development binary, not optimized timing. Repeated warm startup with
the same three cache states and exact release provenance remains open;
no parsed state is claimed to survive processes. The earlier
[022e4d59 release profile](https://github.com/mkusaka/modpkg/actions/runs/53008122105)
matched 12 real workload/platform/cache conditions across 72 measured
samples. The initial goals of at least 2x cold and 5x warm were met in
4/6 cold and 2/6 warm conditions respectively. Windows process write
bytes remained higher despite lower elapsed time; they are not physical
volume writes. PERF-008, PERF-015 and PERF-021 remain restricted, and
the final exact release and wider manager/OS measurements are still
required. No phase gate is closed by these scoped results.

## CLI backlog

The seven auth callback tests cover one interactive retry, unchanged
caller options, web challenge selection and the non-TTY guard. These use
in-memory inputs. They do not prove end-to-end login or browser behavior.

Verify each command against the pinned npm CLI with success and failure
fixtures. Compare exit status, stdout, stderr, JSON, side effects, aliases,
options and workspace behavior. Use isolated registries for writes.

- [ ] CLI-P0 — ci, install, uninstall, update, run, start, test, exec, init
- [ ] CLI-P1 — ls, explain, query, outdated, dedupe, prune, rebuild, view, pkg, config, cache, audit, link, pack
- [ ] CLI-P2 — publish, unpublish, login, logout, whoami, token, access, owner, team, org, profile, dist-tag, deprecate, version, search, ping
- [ ] CLI-P3 — remaining commands, aliases, abbreviations, options, diagnostics and output formats across the CLI

The [Rust matrix on 4b02338](https://github.com/mkusaka/modpkg/actions/runs/52124924350)
passed on Linux, macOS and Windows after correcting directory link fixtures.
The scoped pack fixture compares tar and gzip bytes, including a binary,
README, nested file, long and Unicode names and numeric ordering. The Linux
monorepo check also compares the complete archive and JSON report for each
of the 12 pinned npm workspaces packed separately. All 12 matched locally
with Node 24.24 and npm 12.2.3 using offline mode and disabled scripts.
This does not establish parity across Node versions or publish lifecycles.

Registry exec under an explicit request checks the selected tag against
the installed source. Before reusing an execution cache with lifecycle scripts disabled, mod
compares each package to the integrity-verified archive and checks the
installed layout under the execution lease. Changed files force a fresh
install. Windows checks each executable shim against the bin-links templates.

The filtered update check runs both named and unnamed workspace roots
with `update --save -w a` and `update --save --no-workspaces`. It compares
each manifest and lock range against npm. Shared root providers can affect
unselected owners. An exact incoming pin protects only its own provider.

## Compatibility backlog

[Linux at 05e0480f](https://github.com/mkusaka/modpkg/actions/runs/52399893916/job/162085369061)
matched all four V7 cases with 34 entries each. The full archive step
took 19.70 s there and 7.29 s [at 2cd36ee5](https://github.com/mkusaka/modpkg/actions/runs/52400864196/job/162088821042)
with the invalid inputs running alongside successful installations.
Both jobs passed all 16 format, compression and umask combinations.
These are single observations on separate runners.

The [tarball replay](tools/tarball-parity.py) constructs plain and gzip-compressed
V7, USTAR, GNU and PAX packages and compares npm and mod under umasks 022 and 077. It
checks binary bytes, Unicode and long paths, file and directory modes,
empty directories, ignored links, repeated names, 512-byte boundaries,
.gitignore and .npmignore ordering, and both lockfiles. Invalid gzip and
non-tar inputs must fail with matching status and unchanged public locks.
[Linux at 8445c1a8](https://github.com/mkusaka/modpkg/actions/runs/52262968383/job/161621110954)
also matched npm on concatenated gzip streams with an empty member, splits
inside a tar header and file, and optional trailing zero padding. A damaged
CRC on the last member failed on both sides without changing the public lock.
The comparison uses offline local archives with installation scripts disabled.

Checked items have a repeatable test for the stated scope. They do not certify
all npm inputs. At [39e0326](https://github.com/mkusaka/modpkg/actions/runs/52132565574)
all 261 clean comparisons passed on Linux. Of those, 256 had identical hidden
locks and five production installations created no module tree on either side.
The 87 projects contributed 1,279,575 entries for ci, 1,278,580 for install
and 322,751 for ci --omit=dev. The comparison checks paths, types, byte
digests, permissions and link targets. It excludes timestamps and ownership.

- [ ] COMPAT-P0 — finish tarball extraction parity, including platform-specific and malformed archives
- [x] COMPAT-P0 — compare complete module trees in CI, including types, bytes, modes and literal link targets
- [x] COMPAT-P0 — compare public and hidden lock bytes in the pinned corpus without normalization
- [ ] COMPAT-P1 — verify Arborist dependency flags across all graph, link, peer and omission cases
- [x] COMPAT-P1 — track individual static upstream cases with paths, revisions, lines and Rust targets
- [x] COMPAT-P1 — compare script-enabled generated projects, including allow, deny, workspace and repeated installs
- [x] COMPAT-P2 — run 87 [pinned projects](tools/projects.txt) across ci, install and ci --omit=dev in four CI shards

External corpus installs use --ignore-scripts. The separate script fixtures and
real project checks cover different risks. See [the comparison procedure](README.md#full-installation-comparison).

## Performance backlog

The numbering below separates parallel fetch from parallel extraction. For
each item record the workload, hardware, toolchain, cache state, repeated
timings, peak memory and correctness checks. Record measured reasons for
rejecting an optimization. Existing partial implementations stay open until
verified. Use [bench.py](tools/bench.py) for the serial and parallel baseline.

The findings link to the measured workloads and revisions. “Restricted”
identifies the supported path. “Decision measured” records a comparison
that informed a release default. Neither label certifies broader coverage.
Use the [benchmark index](tools/optimization-bench.md#performance-status)
to locate the controls and platform limits.

| ID | Priority | Task | Required evidence | Finding or remaining check |
| --- | --- | --- | --- | --- |
| PERF-001 | PERF-P0 | Extracted package cache | Integrity, invalidation and warm install timings | [Measured](tools/optimization-bench.md#small-repeated-archives-perf-001). Direct extraction won for multi-file pairs on ext4 and XFS. Disk replay won for the single 4 MiB file. |
| PERF-002 | PERF-P0 | Copy-on-write materialization | Mutation isolation, filesystem support and copy fallback | [Measured](tools/optimization-bench.md#linux-snapshot-streaming-perf-021). Keep the copy path for filesystems without cloning. |
| PERF-003 | PERF-P0 | Parallel fetch | Throughput and request limits under delay | [Measured](tools/optimization-bench.md#delayed-fetching-and-offline-extraction-perf-003-and-perf-004). The four-worker and larger limits apply to pending requests, independent of CPU use. |
| PERF-004 | PERF-P0 | Parallel extraction | Sibling concurrency, collisions and CPU scaling | [Measured](tools/optimization-bench.md#delayed-fetching-and-offline-extraction-perf-003-and-perf-004). [Collision tests](crates/arborist/tests/reify_workers.rs) also require a clean rejection before worker writes. |
| PERF-005 | PERF-P0 | Fetch and extraction pipeline | Bounded buffering, overlap and cancellation | [Measured](tools/optimization-bench.md#in-flight-registry-archives-perf-005). Sampled RSS covers two blocked transfers. Use the rollback probe for cancellation and retry. |
| PERF-006 | PERF-P0 | Request deduplication | Request counts, independent credentials and errors | [Measured locally](tools/optimization-bench.md#queued-registry-identities-perf-006). [Linux release](#linux-release-checks-for-perf-006-and-perf-010) checked both authenticated paths after a 401. |
| PERF-007 | PERF-P0 | HTTP connection pooling | Connection reuse, TLS and origin separation | [Measured](tools/optimization-bench.md#tls-and-scoped-registry-pools). Serial TLS uses one connection per origin. Repeat when changing client or trust settings. |
| PERF-008 | PERF-P0 | Incremental installation | Unchanged and small edits, rollback and disk writes | [Restricted](tools/optimization-bench.md#incremental-dependency-edits-perf-008). Linux flat registry edits have rollback and reuse results. [Native macOS checks](#perf-008-macos-volume-and-incremental-checks) passed on the tested volume. One conflicting dev subtree supports omission and restoration on ext4 and XFS. The batch probe adds a flat dev sibling to that subtree. More complex nested edits require full staging. |
| PERF-009 | PERF-P1 | Reduce existence checks | Filesystem call counts | [Measured](tools/optimization-bench.md#scoped-metadata-probes-perf-009). Keep syscall counts separate from untraced elapsed times. |
| PERF-010 | PERF-P1 | Adaptive concurrency | Resource bounds and throughput under load | [Measured locally](tools/optimization-bench.md#sustained-mixed-delay-queues-perf-010). [Linux release](#linux-release-checks-for-perf-006-and-perf-010) confirmed the final single request at each limit. |
| PERF-011 | PERF-P1 | Memory optimization | Peak RSS on large mixed trees | [Measured](tools/optimization-bench.md#same-host-workspace-memory-perf-011). Six alternating pairs confirm lower RSS for the combined Arborist changes. |
| PERF-012 | PERF-P1 | String interning | Allocation counts and memory savings | [Measured](tools/optimization-bench.md#ordered-inventory-groups-perf-011-and-perf-012). Allocation savings apply to repeated names. Keep the distinct-name control. |
| PERF-013 | PERF-P1 | JSON parsing | Parse cost, ordering and round trips | [Measured](tools/optimization-bench.md#lock-parsing-and-validated-reuse-perf-013-and-perf-015). Keep byte-order checks for both lock versions and the hidden projection. |
| PERF-014 | PERF-P1 | Streaming integrity verification | Large archives, truncation and corruption | [Measured](tools/optimization-bench.md#declared-archive-length-perf-011-and-perf-014). Combine declared-size, short-read and corruption tests with the large snapshot probe. |
| PERF-015 | PERF-P1 | Lockfile cache | Invalidation, stale inputs and warm startup | [Restricted](tools/optimization-bench.md#lock-parsing-and-validated-reuse-perf-013-and-perf-015). Matching and stale public references are tested within one invocation. [Installed cache validation](tools/optimization-bench.md#installed-lock-cache-validation) reuses npm's hidden lock across runs. No parsed state crosses processes. |
| PERF-016 | PERF-P1 | Startup latency | Repeated no-op and command startup | [Measured](tools/optimization-bench.md#installed-launcher-overhead). Report the installed launcher separately from direct native startup. |
| PERF-017 | PERF-P2 | Allocator comparison | Throughput and peak RSS | [Decision measured](tools/optimization-bench.md#perf-017-allocator). Keep the system allocator given higher jemalloc RSS and mixed elapsed times. |
| PERF-018 | PERF-P2 | PGO | Independent training and evaluation sets | [Decision measured](tools/optimization-bench.md#perf-018-profile-guided-optimization). Keep PGO opt-in. The two release evaluations held out the same checkout project. |
| PERF-019 | PERF-P2 | BOLT | Profiled builds, portability and binary size | [Decision measured](tools/optimization-bench.md#perf-019-bolt). Keep BOLT opt-in given binary growth and higher checkout RSS. |
| PERF-020 | PERF-P2 | HTTP/3 | Transport negotiation, fallback and latency | [Decision measured](tools/optimization-bench.md#native-loopback-transport-comparison). Keep HTTP/3 experimental given the release results and UDP failure cost. |
| PERF-021 | PERF-P2 | OS-specific I/O | Linux, macOS and Windows profiles | [Restricted](tools/optimization-bench.md#pinned-project-replay-on-three-platforms). [Paired process counters](tools/optimization-bench.md#paired-process-io-on-ce944c19-perf-021) show higher Windows write volume in all four cases despite lower elapsed time and peak memory. [Large verified copies](tools/optimization-bench.md#large-file-snapshots-on-macos-and-windows) use a bounded 64 KiB buffer on all three. [Release profiles](https://github.com/mkusaka/modpkg/actions/runs/52355831210) confirmed 1,027 to 131 file calls in all eight pairs on each host. [Windows archive buffering](tools/optimization-bench.md#windows-archive-buffering-on-b1fdda27-perf-021) reduced process write counts by 38–81% across four cases with similar byte counts. |

### Linux release checks for PERF-006 and PERF-010

[The 880ca41f release job](https://github.com/mkusaka/modpkg/actions/runs/52344276575/job/161895244256)
used Linux x86-64, four logical CPUs, rustc 1.100.1 and Node 24.24.0.
In three independent registry tests the first caller received 401 and
three queued callers obtained the verified archive using the second
registry path. Every run made two cold GETs and no warm GET. Median
cold time for the four callers was 45.733 ms. A single verified warm
read took 0.045 ms. Median process peak RSS was 26,432 KiB.

The mixed-delay workload served 257 distinct archives on loopback and
delayed every fifth response by 5 ms. Each row gives separate medians
of three cold installations and three offline installations.

| Client | Cold ms | Offline ms | Cold peak KiB | Offline peak KiB |
| --- | ---: | ---: | ---: | ---: |
| npm 12.2.3 | 1,310.04 | 681.07 | 179,064 | 142,160 |
| mod default | 148.76 | 29.71 | 18,356 | 15,560 |

The complete seven-client matrix matched all 42 installed trees and
both locks. Each cold run fetched 257 archives. Offline runs made no
connections. The last batch had one pending request at each explicit
worker limit (1, 2, 4, 16 and 32). The 32-worker request is capped at
16. These measurements cover synthetic packages with scripts disabled.

- Binary SHA-256 `42d3e10cfe302966bb496da459242a8804e008e04a593ec0f975ddcc07d90571`
- Archive corpus SHA-256 `3b712ebee816a188b988dcfb934bcc64cbeb5192518d46ef2c7bea2825397822`
- [Reproduction commands](.github/workflows/release-bench.yml)

### PERF-008 hoisted production leaves

Multiple top-level leaves may now be retained when all their incoming
edges belong to verified direct production packages. The Linux debug
[two-leaf probe](tools/optimization-bench.md#incremental-dependency-edits-perf-008)
matched npm on both lockfiles and retained all eight files across six
timed edits. Restaging rewrote 16,692 bytes per edit. A separate run
passed the complete 36-row report check with four packages, 4,096-byte
assets and one trial. The partial publication unit suite passed 34 tests.
The flat-tree result excludes nested placements and lifecycle builds.

The incremental probe also removes the shared leaf from the project's
direct dependencies. npm must place it at the top level for three direct
production parents. The fast path checks each incoming edge, the stable
parent, the leaf's registry identity, and the verified payload. A missing,
omitted, nested or unreferenced leaf cannot qualify through this rule.

A local Linux debug run used four packages with 4,096-byte assets and
three trials of each operation. npm 12.2.3 and mod retained all eight
production files in all trials. The forced restage replaced eight files
(16,685 bytes) per operation. No warm trial contacted the registry.
The probe compared snapshots and both lockfiles, then exercised payload
corruption and failed integrity checks.

| Operation | mod median | Forced restage median |
| --- | ---: | ---: |
| Omit one dev dependency | 59.04 ms | 83.68 ms |
| Restore it | 100.09 ms | 61.32 ms |

These measurements were taken alongside other builds. They show reduced
file replacement and do not establish a latency improvement. Run
`tools/bench-incremental.py` with `--count 4 --bytes 4096 --runs 3` and
inspect the six `hoisted-` rows to repeat the comparison.

### PERF-008 development packages sharing production targets

The development package in this fixture requests a direct production
dependency. The previous native build replaced production files during
omission. The first fix retained them during omission and restoration but
still replaced them when the dev package became a production dependency.
The revised plan validates the direct incoming edge and checks every
outgoing production request against unchanged installed targets. A
second incoming edge, missing target or omitted target disqualifies
the changing parent. Invalid plans use ordinary Rust staging.

Three rotated Linux Ohm trials per client matched npm 12.2.3 including
both locks, without a warm registry connection. npm and mod retained
eight files per edit. Forced restaging changed eight files (16,556 bytes).
The subsequent corruption, rollback and promotion checks passed.
Concurrent development builds limit timing comparisons.

| Median | npm | mod | Forced restage |
| --- | ---: | ---: | ---: |
| Omit dev | 673.42 ms | 26.58 ms | 37.00 ms |
| Restore dev | 738.44 ms | 23.65 ms | 35.34 ms |

```sh
python3 tools/bench-incremental.py "$MOD" "$NPM_CLI" --dev-parent --count 4 --runs 3 --bytes 4096 > dev.jsonl
python3 tools/check-perf-probes.py incremental --dev-parent --count 4 --runs 3 dev.jsonl
```

The same command now also measures a conflicting development dependency.
The root requests stable-0000 at 1.0.0 and only-development requests it at
2.0.0. npm must put the second copy under only-development, with the dev
flag set. The report requires six shared rows and six nested rows. Every
trial checks the complete tree, both lockfiles and zero warm requests.
[The nested baseline on 1d648366](https://github.com/mkusaka/modpkg/actions/runs/52443813729/job/162234454296)
matched npm 12.2.3 with zero warm requests in three trials per operation
on ext4 and XFS. npm retained all eight production files. Both native
variants replaced all eight files (16,556 bytes) on every edit. Native
median restore time was 5.110 ms on ext4 and 5.561 ms on XFS.

[Restoration at 9491af3d](https://github.com/mkusaka/modpkg/actions/runs/52446824463/job/162242978989)
preserved all eight production files in all three trials on each volume.
The ext4 and XFS medians were 3.935 and 3.933 ms, respectively, versus
4.234 and 4.159 ms with forced restaging on the same runners. Omission
still replaced 16,556 bytes in each trial on that revision.

[The two-way check on 1e7488a7](https://github.com/mkusaka/modpkg/actions/runs/52451466487/job/162260765779)
matched the complete npm tree and both locks on ext4 and XFS. Each
operation ran three times per volume with zero warm registry connections.
All 12 native trials preserved the eight stable payload files. All 12
forced-restage trials rewrote those eight files (16,556 bytes per edit).
The byte count excludes the edited subtree and metadata writes.

| Filesystem | Operation | npm median (ms) | mod median (ms) | Forced restage (ms) |
| --- | --- | ---: | ---: | ---: |
| ext4 | Omit dev | 224.709 | 4.188 | 4.308 |
| ext4 | Restore dev | 233.230 | 4.105 | 4.202 |
| XFS | Omit dev | 231.614 | 4.247 | 4.639 |
| XFS | Restore dev | 235.282 | 4.280 | 4.533 |

The gate requires retention in both directions. Omission is limited
to the same dev parent and its one conflicting leaf. The parent and
child must independently match their pinned archives. A changed file,
an unexpected sibling or a link disqualifies the plan. Other nested edits
continue to use full staging. The CLI regression removes the nested archive before an
offline restore and checks that failure leaves the old files and locks
untouched. Publication tests cover interruption after the parent moves
and unexpected children before publication and during rollback.

### PERF-008 reverse-ordered indirect dependencies

Two direct parents depend on the same 16-package chain. The dependency
names run in descending order, so an ascending scan encounters the tail
first. This Linux development run used npm 12.2.3 and the local Ohm build
before the integration of a3c9d23. Three rotated offline trials per client
matched the npm snapshots including both locks. No measured operation
opened a registry connection. Both npm and mod kept all 36 production
files. The control replaced 36 files (75,233 bytes) on each operation.

| Median under concurrent builds | npm | mod | Forced restage |
| --- | ---: | ---: | ---: |
| Omit dev | 2,423.90 ms | 445.49 ms | 143.77 ms |
| Restore dev | 4,081.83 ms | 143.46 ms | 321.11 ms |

Omission was slower with reuse in this run. Repeat on an idle release
runner before drawing timing conclusions. Reproduce from the project root
with the paths to the native executable and the pinned npm entry point.

```sh
python3 tools/bench-incremental.py "$MOD" "$NPM_CLI" --chain 16 --count 18 --runs 3 --bytes 4096 > chain.jsonl
python3 tools/check-perf-probes.py incremental --chain 16 --count 18 --runs 3 chain.jsonl
```

### PERF-008 macOS volume and incremental checks

[The native macOS job on 26e82e22](https://github.com/mkusaka/modpkg/actions/runs/52352819127/job/161924598983)
passed 31 partial publication tests, including exclusive rename, swap,
stale input and rollback cases. The offline comparison ran one trial
per variant with four production packages and 4,096-byte assets. All
24 reports passed the sample and median checks from 3e2da07f. For the
shared dependency, npm 12.2.3 and mod kept all eight production files
during omission and restoration. The forced restage replaced all eight
files (16,685 bytes) in each direction. Complete snapshots and both
lockfiles matched npm, with no new registry connections. Mixed scoped
and unscoped edits also retained eight files per variant.

This is a correctness check on one macOS volume. It does not establish
a timing advantage or enable partial publication for nested changes.
Unsupported volumes continue to use full staging.

### PERF-005 overlap and failure probe

[Linux response buffering at 51ed2b2f](https://github.com/mkusaka/modpkg/actions/runs/52258639165/job/161606799961)
held back one byte from each of two concurrent cold responses. With
3 MiB per payload the process used no spool files and its high-water mark
at that point was 16,068,608 bytes. For 8 and 24 MiB it used two private
spools and measured 13,840,384 and 13,856,768 bytes respectively. These
are observations before release, not maximum memory over extraction.
The complete payloads and public lock were checked after installation.

[Linux on 16ef953](https://github.com/mkusaka/modpkg/actions/runs/52227612086/job/161507772037)
extracted dep-07 while the registry held dep-00. The first 16 of 24
requests ran, the next eight were never sent and rollback succeeded.

[The pipeline probe](tools/test-pipeline.py) holds the first response until
another package manifest is readable in Arborist's staging tree. With two
workers, a required 404 must prevent the second batch of eight packages
from starting and leave the public lock intact. The probe checks cleanup
separately from the timed trials. It does not measure peak buffering.

### PERF-006 experiment

Mixed integrity strings now share the same in-flight lock for their strongest
digest. In three loopback trials using 12 requests, two distinct archives
and an 80 ms delay, cold GET counts fell from four to two per run. npm made
12 requests per cold run. All warm runs made zero requests and the trees
matched. Run `tools/bench.py` with `--count 12 --unique 2 --mixed-integrity
--delay-ms 80 --runs 3 --resources`. Timing comparisons on the shared
development machine are inconclusive.

Public registry metadata honors explicit freshness for up to a day, subtracting
Age and bypassing fresh reads when requested. `tools/metadata-parity.py`
compares seven install policies and view with npm 12.2.3. All 64 invocations
matched on request counts. Stale public metadata now uses conditional GET
when the cache pointer includes a validated ETag. The loopback regression
expects four requests for five reads, including two bodyless responses,
one changed document and removal after no-store.

Attestation verification tests use a caller-provided verifier as in the
mocked upstream fixtures. The optional Sigstore provider has separate fixture checks above.


A Linux development build using Ohm and Node 24.24.0 installed 16 package
names sharing two archives on a loopback registry with 25 ms response delay.
The previous 870685c build fetched 8 to 11 archives per cold run. The
in-process cache fill lock reduced that to two in each of five cold runs.
The warm runs made zero requests. The comparison used a complete lock header
so the previous executable could pass tree comparison. The CI fixture also
checks the missing-header case. Verified cache contents are shared by cache
root and integrity. Failed downloads are retried by the next caller under its
own credentials. Independent processes may still download concurrently.

```sh
python3 tools/bench.py target/debug/mod "$oracle" --count 16 --unique 2 --runs 3 --delay-ms 25 --compare-serial --resources
```

Three independent cold samples with the header omitted recorded a median
66.8 ms and 16,715,776 bytes peak RSS for mod, versus 120.9 ms and
15,888,384 bytes for serial mod. These observations came from a shared
development machine during compilation. They are not release benchmarks.
The test gates request counts and output equality, not wall time.

### PERF-001 and PERF-002 experiments

The extraction cache lives for one install and only handles repeated
verified registry archives. SRI selects a candidate. A byte comparison
rejects distinct archives sharing an SRI hint. Eight slots retain at most
4 MiB of compressed bytes, 32 MiB of file contents and 4,096 files each.
Independent destination files use Linux FICLONE when available and ordinary
copies otherwise. The tests check mutation isolation and mismatched bytes.
The [Linux probe](.github/workflows/materialization.yml) counts successful
clones and checks mutation isolation across seven 4 MiB trials on ext4 and
XFS. Its timer excludes file creation, validation and writeback.
[Release probe on f671587](https://github.com/mkusaka/modpkg/actions/runs/52233334377/job/161525935062)
measured 0 of 7 clones on ext4 (693,793 ns median) and 7 of 7 on XFS
(18,671 ns median). Both preserved source bytes after destination writes.
These measurements compare operations on different filesystems. Linux callers
can supply an open candidate directory to `stage_verified`. Reuse is
limited to small counts of large, flat regular files and requires full
verification in private staging. The CLI does not persist expanded data
automatically. See the [measurements](tools/optimization-bench.md#performance-status)
for workloads where staging was slower.

[Four-alias release probe on a26e329](https://github.com/mkusaka/modpkg/actions/runs/52234528163/job/161529711551)
alternated seven trials with verified archive reads, extraction and teardown.
On ext4 median time fell from 4.33 ms to 3.33 ms with reuse. On XFS it
fell from 4.31 ms to 3.06 ms. These results apply to the compressible
5,102-byte fixture only. Missing and corrupt archives still fail after warming.

[Linux release installs on de7ca5c](https://github.com/mkusaka/modpkg/actions/runs/52234185426/job/161528607094)
used 12 aliases of three archives, five trials per condition, with scripts
disabled. Cold installs made 12 loopback requests with npm and three with
mod. Warm installs made none. All trees and hidden locks matched. These
medians include process startup and installation, so they do not isolate
the effect of cloning.

| Filesystem | Cache | mod (ms) | npm (ms) |
| --- | --- | ---: | ---: |
| ext4 | Cold | 23.01 | 421.21 |
| ext4 | Warm | 21.64 | 347.57 |
| XFS | Cold | 48.07 | 420.78 |
| XFS | Warm | 29.71 | 340.50 |

Run tools/bench.py with --count 16 --unique 2 --runs 5 --extra-files 64
--file-bytes 8192 --resources and --baseline pointing to the pre-cache
debug executable. The original extra SHA-512 pass regressed warm median
time from 1,797 to 3,411 ms. Replacing that pass with byte comparison gave
the following paired medians on a shared Linux host during compilation.
Every run compared the installation with npm, including hidden locks.

| Cache | Pre-cache ms | Reuse ms | Pre-cache peak RSS bytes | Reuse peak RSS bytes |
| --- | ---: | ---: | ---: | ---: |
| Cold | 936.5 | 753.6 | 20,029,440 | 18,812,928 |
| Warm | 2,274.0 | 1,288.5 | 16,736,256 | 15,568,896 |

Both implementations made two cold requests and zero warm requests per
trial. Scheduling noise and the debug build preclude a release speed claim.

### PERF-007 connection reuse

With --keep-alive --compare-serial --count 24 --runs 3 --resources the
loopback server counted 24 cold GETs per run and 0 warm GETs. The serial
mod process used one TCP connection per cold run, parallel mod used 6, 8
and 8, and npm used 15 in each run. Warm offline installs accepted no
connections. The Linux CI alias benchmark checks serial reuse on HTTP/1.1.
Linux release CI additionally exercises one and two HTTPS origins using
a short-lived local CA and scoped registry configuration. Each origin
serves only its assigned paths. The serial case requires one connection
per origin, and offline runs reject connections as well as requests.
[Linux release job 161383576706](https://github.com/mkusaka/modpkg/actions/runs/52188865173/job/161383576706)
matched 36 HTTPS trees on 265fb30. Parallel mod used 8 connections with
one origin and 9, 9 and 8 with two. Serial mod used one per origin.
All offline trials used zero. See [measurements](tools/optimization-bench.md).

### Incremental scans and verified downloads

[PERF-008 on f5cee718](https://github.com/mkusaka/modpkg/actions/runs/52258370912/job/161605909053)
compared offline release installs against npm over three trials per case
with 24 stable packages. For a version-only edit, median npm / mod wall
times were 228.48 / 5.34 ms on ext4 and 229.62 / 5.43 ms on XFS.
Neither replaced stable package files. Mod refreshed only the hidden
lockfile and recorded 16 block outputs versus 40 for npm. An unchanged
mod install had zero block outputs on both filesystems. In this baseline, removing and
restoring one dev dependency rewrote 48 retained files in mod.

[Controlled verification](https://github.com/mkusaka/modpkg/actions/runs/52261335321/job/161615676831)
later retained all 48 files, with zero replacements on both filesystems.
[The multi-package comparison](https://github.com/mkusaka/modpkg/actions/runs/52263582837/job/161623136239)
also covered two dev changes, a retained scoped package, nested assets and
repair after cache corruption. This Linux path supports up to 16 unscoped
edits during an offline install with scripts disabled. [Mixed edits at af1e3493](https://github.com/mkusaka/modpkg/actions/runs/52277535232/job/161669391196)
matched npm on both ext4 and XFS, including the hidden lock. Each variant
preserved eight files, recovered from a corrupt cached addition and made
no network requests during offline edits.
It requires a flat SHA-512 verified registry graph without bins, hooks or
workspace links. Other edits still need ordinary staging.
[Release rollback checks](https://github.com/mkusaka/modpkg/actions/runs/52264137920/job/161624950176)
covered HTTP 404 and EINTEGRITY on both ci and install. The incremental
failures preserved all five observed files including both locks, then
retried only the missing archive.
Do not extrapolate these local-cache results to network installs.

PERF-009 instrumentation on Linux compared Rust call sites against
6f14fb2 for an unchanged 100-package install. Canonicalization calls
fell from 304 to 203 and symlink metadata reads from 407 to 305.
Removing one dependency reduced staging parent creation calls from
99 to zero. With no hidden lock and one missing asset per package,
batching directory checks reduced metadata reads in diff.rs from
4,655 to 2,576. These counts measure selected Rust calls, not syscalls.

For PERF-002 and PERF-014, cached content above 4 MiB is eligible for
Linux FICLONE into a private temporary file. Verification reads the snapshot,
including exact size and digest. On unsupported filesystems the same
temporary file receives a streamed copy with integrity verification.
[The verified snapshot probe on f968506](https://github.com/mkusaka/modpkg/actions/runs/52233880503/job/161527660120)
included integrity verification of 4,198,400 bytes. Seven streamed reads on
ext4 had a 9,578,183 ns median. Seven XFS clones had a 7,920,241 ns median.
Both rejected changed bytes on a fresh read while retaining the original snapshot.

For PERF-014, verified downloads above 4 MiB spill to a private temporary
file. Callers requesting a byte vector still materialize it. Two Linux
Ohm development runs per build compared 6f14fb2 with the streaming
change using tools/bench.py --count 1 --extra-files 1 --file-bytes 33554432
--runs 2 --resources. Cold peak RSS fell from 35,672–35,852 KiB to
18,068–18,216 KiB and warm RSS from 34,080–35,012 to 17,416–17,532 KiB.
Median cold time rose from 7,438 to 8,580 ms and warm time fell from
7,425 to 6,813 ms. Both builds made one cold request and zero warm
requests with matching trees and locks. Two runs under contention
are insufficient to establish a speed improvement.

### PERF-010 worker limits

On Linux, Ohm development builds of fcedda2 and the same tree with adaptive
scheduling were compared using tools/bench.py. With 32 packages delayed
50 ms each, three runs reached 8/8/8 versus 11/16/15 concurrent requests.
An explicit --maxsockets=1 held the peak to one in all three runs.
Cold median time changed from 443 to 376 ms and warm from 71 to 128 ms.
For 160 packages with --keep-alive --delay-ms 25 --delay-every 5 --runs 2
--resources, cold median time changed from 987 to 1,026 ms and warm from
979 to 317 ms. Cold peak RSS grew from 22,084 to 26,052 KiB and warm
from 17,928 to 19,072 KiB. Request totals and trees matched. Concurrent
builds added noise. The adaptive limit trades memory for parallelism and
does not consistently improve elapsed time on these workloads.

### PERF-011 and PERF-012 inventory indexes

[574a761](https://github.com/mkusaka/modpkg/actions/runs/52238600967/job/161542636930)
reduced the 2,001-node allocation probe to 6,668,798 requested bytes
and 4,724,927 retained bytes after reserving secondary realpath keys
for non-links. Both 10,000-node cases matched 030c3d4. The linked alias
regression, inventory and upstream tree tests passed.

[Baseline a9f2b0b](https://github.com/mkusaka/modpkg/actions/runs/52238032894/job/161540805201)
and [optimized 030c3d4](https://github.com/mkusaka/modpkg/actions/runs/52238168477/job/161541251866)
ran the same single-threaded counting allocator. For 10,000 nodes and
1,000 distinct names, allocations fell from 39,614 to 30,614. Retained
bytes stayed at 9,751,964. With all names distinct both took 30,120
allocations. Reserving space for 2,001 virtual nodes reduced requested
bytes from 8,890,954 to 6,912,678 and retained bytes from 5,383,455 to
4,788,247. This measures allocator requests, not process RSS. The second
job subsequently failed the linked-project snapshot mentioned above.

A counting allocator measured insertion into empty secondary indexes
for 10,000 prebuilt nodes with 10% aliases and 20% funding entries.
With unique names, sharing locations and compacting singleton buckets
reduced allocation calls from 160,204 to 30,215 and retained heap from
19,997,639 to 10,185,132 bytes. At 1,000 distinct names the same measures
fell from 133,592 to 45,403 calls and 15,113,009 to 9,632,774 bytes.
These deltas exclude the prebuilt nodes and are not process RSS.

Three interleaved Linux Ohm development runs on a 1,000-name fixture with
100 unique archives compared the scheduler build with and without these
index changes. Cold median peak RSS changed from 33,488 to 33,312 KiB
and incremental from 35,676 to 33,660 KiB. Trees and both locks matched
npm, with 100 cold and zero warm requests. Median time increased from
3,333 to 4,289 ms cold and 1,296 to 2,148 ms incremental. Concurrent
builds produced cold times ranging from 998 to 4,532 ms. Recheck release
builds on an idle machine before drawing timing conclusions.

The [semver predicate benchmarks](tools/semver-bench.md) compare direct
range matching with constructing a Range, separating allocation counters
from timed runs. Both paths must produce the same match counts.

### PERF-013 lockfile parsing

[Borrowed rendering](tools/optimization-bench.md#borrowed-lock-rendering)
reduced changed snapshot allocations from 20 to 8 for v2 and 16 to 6
for v3 on Linux development builds. Previously sorted inputs took two
allocations each. The local npm comparison matched 288 renderings,
including JavaScript index ordering and Unicode collation ties.

[Projection baseline at e8ff36bf](https://github.com/mkusaka/modpkg/actions/runs/52268174305/job/161638239546)
verified serialized bytes for 2,001 public records and 2,000 hidden records.
The public table requested 7,506,326 bytes in 50,049 allocations. The
hidden table requested 7,506,334 bytes in 50,050 allocations. Both
performed 4,021 reallocations. The candidate reserves the package table,
moves priority fields without rebuilding the metadata map and validates
the hidden root without serializing its discarded dependency declarations.

[9892fa8](https://github.com/mkusaka/modpkg/actions/runs/52239057994/job/161544091671)
measured 1,001 records. Parsing v2 and v3 used 12,050 and 7,038 allocations.
Unchanged snapshot rendering allocated nothing. Changed snapshot rendering
used 20 and 16 allocations versus 24,092 and 14,073 for the generic path.
These counts exclude constructing the owned candidate. The probe checks
byte identity, BOM, CRLF, key order and JSON round trips.

Within one install, retain the original lockfile bytes and compare the
rendered package table with the immutable input tree. A counting allocator
on a 5,000-package synthetic v3 lock measured 100,063 allocations before
and zero after for unchanged rendering. Changed rendering dropped from
230,153 to 15,029 allocations. The equivalent v2 figures were 190,088 to
zero and 440,208 to 30,034. These figures cover the renderer only.

Five alternating Linux Ohm development runs of install --package-lock-only
--offline --ignore-scripts before and after input reuse, before the final
sorting optimization, retained the original lock bytes for semantic-release
and its GitHub plugin. Median peak RSS fell from 35,888 to 33,324 KiB and
34,928 to 32,428 KiB respectively. Median time moved in opposite directions,
from 1,057 to 1,813 ms and 1,682 to 1,383 ms. Timing remains inconclusive.

### PERF-021 release replay on 9802b809

[Release I/O profiles](https://github.com/mkusaka/modpkg/actions/runs/52396470189)
ran npm 12.2.3 and mod on lowdb (6a6a4398) and checkout (f548e57e).
Each condition used one warmup and three timed pairs with scripts disabled.
Seeded runs were offline. The empty-cache runs included network time.
Tree and public and hidden lock digests matched for each comparison.
Only Windows checkout used a 300 s per-command timeout for both clients.
All others used 180 s. Times are independent medians. RSS is the median
paired difference in peak memory (mod minus npm). These measurements
apply to these hosted runners and revisions only.

| OS | Project | Cache | npm ms | mod ms | RSS delta MiB | Entries |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| Windows | typicode/lowdb | seeded | 6935 | 508 | -163 | 826 |
| Windows | typicode/lowdb | empty | 8584 | 676 | -142 | 826 |
| Windows | actions/checkout | seeded | 94204 | 9049 | -327 | 16818 |
| Windows | actions/checkout | empty | 103624 | 11751 | -295 | 16818 |
| macOS | typicode/lowdb | seeded | 1081 | 447 | -183 | 818 |
| macOS | typicode/lowdb | empty | 1560 | 485 | -152 | 818 |
| macOS | actions/checkout | seeded | 4057 | 2033 | -458 | 16741 |
| macOS | actions/checkout | empty | 5201 | 2786 | -362 | 16741 |
| Linux | typicode/lowdb | seeded | 543 | 166 | -187 | 819 |
| Linux | typicode/lowdb | empty | 831 | 284 | -154 | 819 |
| Linux | actions/checkout | seeded | 1871 | 346 | -428 | 16734 |
| Linux | actions/checkout | empty | 3078 | 1743 | -325 | 16734 |

### PERF-015 through PERF-021

[The 55686f0 allocation run](https://github.com/mkusaka/modpkg/actions/runs/52239730880/job/161546232112)
used 36,135 allocations and 5,486,682 requested bytes for fresh or stale
actual-tree input. Verified reuse reduced these to 27,114 and 4,533,823.
All three retained 2,188,635 bytes. The probe verified every package's
version, source and integrity, including after a same-length change.
The v2 and v3 changed snapshot renderers made zero reallocations and
requested 1,241,362 and 822,882 bytes respectively.

PERF-015 reuses the parsed public lock within one invocation only when
the current bytes match. A missing or stale hidden lock still requires
checking the input. With 1,000 installed packages and no hidden lock,
six alternating runs checked all provenance fields. Parsing the actual
inventory used 45,230 allocations instead of 60,278 and requested
6,267,644 bytes instead of 8,395,701. No persistent cache file was added.

The [PERF-015 allocation probe](tools/optimization-bench.md#public-lock-validation-allocations)
checks both early and last-package edits. Three Linux development runs
per build reduced requested bytes on an exact match from 3,888,595 to
3,686,576 for 1,000 installed packages. All four cases retained the
same 2,188,635 bytes.

For PERF-016, [config list on Linux](https://github.com/mkusaka/modpkg/actions/runs/52277535291/job/161671901072)
took a median of 4.070 ms (p95 4.149 ms) when probing Node and 1.953 ms
(p95 2.169 ms) with a validated runtime version supplied by the launcher.
All 31 alternating pairs after two warmups produced identical bytes.
This measures the debug Rust process only, excluding JavaScript startup.

For PERF-016, 31 alternating Linux Ohm development process launches after
two warmups produced median times of 8.42 to 7.06 ms for --version,
6.53 to 6.30 ms for --help and 5.34 to 5.15 ms for help install. Empty
offline install with scripts disabled and JSON output moved from 7.09 to
7.20 ms. Output streams matched. These are shared-machine timings.

See [compiler and runtime experiments](tools/optimization-bench.md) for
PERF-017 through PERF-021. The allocator comparison did not justify a
default change. Linux development builds with PGO and BOLT passed
the synthetic installation comparison, with slower warm medians in both
runs. Debug smoke jobs captured resource counters on three platforms. Linux release results now cover two offline project inputs.
The loopback HTTP/3 trial found no benefit. Release profiles on all three
platforms matched the 12-name loopback fixture. [Linux release job 161387844674](https://github.com/mkusaka/modpkg/actions/runs/52190194294/job/161387844674)
also measured registry installs from empty caches on e47ac99. Both projects
reproduced the offline trees including hidden locks. The later ext4 and XFS comparison used synthetic archives.

[Linux release measurements on 227e918](https://github.com/mkusaka/modpkg/actions/runs/52202846541/job/161428416014)
used three alternating pairs per condition. Each trial ran ci with scripts
disabled in a new directory. The seeded runs were offline. The empty-cache
runs included registry requests. Each tree and both locks had to match the
offline reference. Values are median milliseconds on that runner.

| Project | Cache | mod | npm 12.2.3 |
| --- | --- | ---: | ---: |
| typicode/lowdb | Seeded | 241.0 | 869.6 |
| typicode/lowdb | Empty | 531.2 | 1,321.8 |
| actions/checkout | Seeded | 595.7 | 4,038.7 |
| actions/checkout | Empty | 3,087.4 | 5,760.5 |

[Windows on the same revision](https://github.com/mkusaka/modpkg/actions/runs/52202846541/job/161428416175)
matched 826 entries for lowdb and 16,818 for checkout in both modes.
The checkout npm samples spent much longer in elapsed time than in user
and system CPU time. These runner-specific results do not establish a
general speed ratio.

| Project | Cache | mod (ms) | npm 12.2.3 (ms) |
| --- | --- | ---: | ---: |
| typicode/lowdb | Seeded | 1,128.9 | 11,683.4 |
| typicode/lowdb | Empty | 741.8 | 10,948.8 |
| actions/checkout | Seeded | 10,893.6 | 106,281.2 |
| actions/checkout | Empty | 12,135.7 | 119,809.2 |

[macOS on 227e918](https://github.com/mkusaka/modpkg/actions/runs/52202846541/job/161428415895)
matched 818 entries for lowdb and 16,741 for checkout in both modes.
Compare times within each platform. File counts vary across platforms.

| Project | Cache | mod (ms) | npm 12.2.3 (ms) |
| --- | --- | ---: | ---: |
| typicode/lowdb | Seeded | 357.2 | 1,013.9 |
| typicode/lowdb | Empty | 447.2 | 1,482.7 |
| actions/checkout | Seeded | 2,254.3 | 4,020.0 |
| actions/checkout | Empty | 3,686.9 | 6,152.6 |

[Real project checks on 6b73127](https://github.com/mkusaka/modpkg/actions/runs/52231815640)
passed checkout's 128 tests and lowdb's 27 tests. Both package managers
also passed lint, build and synthetic registration on the Homebridge template.
[Linux on ae8e65e](https://github.com/mkusaka/modpkg/actions/runs/52230606683/job/161517329582)
passed 4,093 Nextest tests and 47 reruns with the npm oracle.
[Windows on ae8e65e](https://github.com/mkusaka/modpkg/actions/runs/52230606683/job/161517329128)
passed 3,973 tests. On 6b73127, 59 Linux oracle tests passed but the
workspace run failed the case-variant dependency order assertion. The
updated test checks both root and nested ordering against npm's Arborist.
[Linux on 93c2cc1](https://github.com/mkusaka/modpkg/actions/runs/52232714591/job/161523975126)
passed 4,157 workspace tests, the separate root and nested order comparison
and 59 CLI tests rerun with the npm oracle.

[The full Linux replay on 4b9f813](https://github.com/mkusaka/modpkg/actions/runs/52233998390/job/161528029850)
resolved the tap and React 15 collision from the pinned local registry
and matched the complete 371-node printable tree. The mapped test always
checks a 100-node projection and uses the full fixture in the dedicated
Linux workflow. [Full update on 8f211f4](https://github.com/mkusaka/modpkg/actions/runs/52234768993/job/161530456470)
matched all 349 nodes. The 472-node named update still differed on bundle
membership and supplemental peers.
[Replay on aacf6fa](https://github.com/mkusaka/modpkg/actions/runs/52235276185/job/161532057762)
matched all 371, 349 and 472 nodes after correcting the bundle entry points
and restoring peer declarations in the preview. The two flow projections
always run together. The dedicated workflow also checks both full trees.

## Upstream inventory

The three Windows shim content ports compare generated Bash, batch and
PowerShell scripts byte for byte, changing only the npm/npx target name.
They also verify substitution of the packaged mod entry. No npm or npx
runtime command is installed by these fixtures.

[Registry selection at 021b17e5](https://github.com/mkusaka/modpkg/actions/runs/52259062304/job/161608192763)
checked publish, prepare, stage and three unpublish cases using a Linux
loopback HTTPS registry and a user-scoped CA. The six cases ran without a
registry flag, with a matching user registry and credentials. Project-only
overrides and a parent-path credential did not authorize the operations.
The same job matched 40 shorthands and 567 nopt boolean combinations.
The Linux loopback tests in `publish_mtls.rs` exercise the upload
payload after prepare, hook order and stage warnings from publish.js:28,63
and stage/index.js:243. Single-package operations can also select the
HTTPS registry and exact credentials paired in user config. A manifest
alone cannot redirect an upload.

The forceAuth tests use a loopback HTTPS fixture with a temporary CA and
check the actual request headers, TLS peer and unchanged config after GET.
The scope test exercises both forms of the scope name and verifies
the token and client certificate on each request. Both the selected scope
and its mapping must come from the user or CLI. The certificate pair must
come from user configuration. Responses cannot enter the public cache.
[Arborist vulnerability objects](https://github.com/mkusaka/modpkg/actions/runs/52246247682/job/161566874247)
passed the pinned test/vuln.js assertions and four snapshots. The same
job passed terminal credential tests and exposed CLI option differences.
[The npm v5 audit replay](https://github.com/mkusaka/modpkg/actions/runs/52247924838/job/161572208454)
matched the complete upstream JSON for 156 dependencies using 854
published versions. The audit checks actual release constraints before
flagging a parent whose lock records only an exact child version.
[Sixty workspace comparisons](https://github.com/mkusaka/modpkg/actions/runs/52247221272)
matched including repeated changes to workspace dependencies and moving
a development dependency into production and back.

[Nine audit cases at 542ea5f0](https://github.com/mkusaka/modpkg/actions/runs/52247221307/job/161569966044)
now derive incoming relationships, severity and repair decisions from
tree edges and projected registry histories. Cases include aliases, a
329-dependency filtered tree, missing packuments, Git dependencies and
combined advisories. [CLI transitive audit at b1d6263d](https://github.com/mkusaka/modpkg/actions/runs/52248236654)
checked a pinned child and a published parent with an in-range alternative
against a loopback registry. This run also passed the deprecated dependency
audit and the fresh and offline registry exec comparisons. [The 53249a80 audit tests](https://github.com/mkusaka/modpkg/actions/runs/52249518891/job/161577272186)
matched the complete 518-dependency and 329-dependency snapshots,
including the release window and bundled dependencies. The same job passed
eight synthetic token creation tests. An offline executable alias differed
in the separate CLI comparison. Token creation uses a terminal and explicit
HTTPS registry. The response excludes echoed passwords and private keys.

[Linux at b1d6263d](https://github.com/mkusaka/modpkg/actions/runs/52248236673/job/161573204527)
passed 4,362 Nextest tests, doctests, Clippy, 63 pinned reference cases,
the real CLI comparisons and install tree checks. This was a single OS
job. The formatting check at that revision failed.

[Linked installation replay](https://github.com/mkusaka/modpkg/actions/runs/52246678057)
matched 44 fresh trees and seven incremental policy transitions including
dangling peer links preserved by npm. [Archive comparison](https://github.com/mkusaka/modpkg/actions/runs/52246456158)
matched non-tar, corrupt gzip, CRC and truncation exits on Linux. The
[three real builds](https://github.com/mkusaka/modpkg/actions/runs/52245782967)
passed at 875da520.

[Full Linux comparison at 9ffa6cd9](https://github.com/mkusaka/modpkg/actions/runs/52246829447)
passed on 87 repositories across 261 script-disabled runs. All 2,880,906
entries, 261 public locks and 256 hidden locks matched. Five pairs had no
hidden lock. Every result row, including digests, matched the d94c8969 run.
[Workspace lifecycle replay at d94c8969](https://github.com/mkusaka/modpkg/actions/runs/52244637308)
matched all three installation steps, including the generated bin, manifest
path, script working directory and the first three PATH entries.
The [ecc99e5 Linux suite](https://github.com/mkusaka/modpkg/actions/runs/52241138271/job/161550652470)
passed all nine publish and stage TLS cases and both forceAuth cases.
Two CLI argument tests failed in that run. Later changes require a rerun.

At 875da520, [22 fresh offline installs](https://github.com/mkusaka/modpkg/actions/runs/52245782998)
matched npm with hoisted and linked workspaces across omit and include
policies. [Archive and lifecycle replay](https://github.com/mkusaka/modpkg/actions/runs/52245782990)
also passed. Corrupt gzip data returned 253 on Linux, plain non-archives
returned 1, and neither rejection changed the public lock.

[Focused Linux checks](https://github.com/mkusaka/modpkg/actions/runs/52255311603)
cover inspecting an unverified manifest without authorizing its resolution,
interleaved exec flags, and the optional signed audit fixture.

[Remote packument parity](https://github.com/mkusaka/modpkg/actions/runs/52256135264)
checks the complete request header subset and both snapshots with one
request across anonymous and named fetchers. The JS launcher passes its
Node version. A standalone binary identifies itself as modpkg.

[Registry account and CLI checks](https://github.com/mkusaka/modpkg/actions/runs/52257318675/job/161602457763)
match npm's scoped account lookup for same-host tarball URLs and cross-host
diagnostics. The HTTP transport still restricts actual credential headers to
the configured HTTPS path. Token row formatters match the synthetic npm
inputs. CLI listings redact active credentials before formatting.
[Project checks at fbc23946](https://github.com/mkusaka/modpkg/actions/runs/52256623518)
passed on actions/checkout, lowdb and the Homebridge template.

[Provenance uploads on 718ad7fa](https://github.com/mkusaka/modpkg/actions/runs/52259315206)
checked the encoded destination, serialized packument, artifact digests,
provider-specific predicates, notices and returned transparency log URL.
Both attachment tests passed in default and sigstore-tuf builds. These use
an in-memory signing fixture and recording transport. They do not test
live credential exchange or a public upload.

[OIDC policy checks at ecbee7bc](https://github.com/mkusaka/modpkg/actions/runs/52260214941/job/161611962870)
passed the six identity tests using synthetic issuers, a recording
transport and a separate package per workspace decision. The file cases
check the exchanged credential and exact supplied bundle on the serialized
upload. The executable still requires an explicit trust policy and HTTPS
destination for signing. The job subsequently failed Clippy on the
Arborist verifier callback type.

[Incremental writes on f96dae53](https://github.com/mkusaka/modpkg/actions/runs/52259812082/job/161610623500)
preserved all 48 stable files on both ext4 and XFS in the one-dev-package
benchmark. Omit / restore block outputs fell from 3,280 / 3,416 to
16 / 152. npm recorded 40 / 176. The reuse path is limited to verified
flat Linux installs without lifecycle scripts.

The Nextest matrix separately checks the Rust regressions for nine
[known behavior differences](tools/port-differences.json). They cover
seven token cases, HTTP credentials and the Emacs viewer argument. No passing divergence test contributes to the literal count.

The [npm-normalize-package-bin tests](crates/npm-normalize-package-bin/tests/upstream.rs)
cover 22 registrations in v6.0.0. Each Rust case checks the cleaned
manifest and repeated normalization. The Node comparison restores RegExp
and function inputs that JSON cannot represent, using the normalizer
resolved from the pinned npm-pick-manifest package.

The reviewed literal count is 4,743 of 4,752, leaving 9 unmapped.
305 dynamic sites have 3,255 reviewed cases tracked separately.
Of 310 dynamic sites, 5 are unreviewed and 0 are partial with 0 known
cases outstanding. [Pending dynamic inputs](tools/pending-dynamic.json) identifies 0 test inputs
and lists only explicit skips. This describes the detected registrations, not a
proof that all dynamically generated tests were discovered.
[The f8652b6 Arborist job](https://github.com/mkusaka/modpkg/actions/runs/52239440044/job/161545303432)
passed the five release-window cases and seven scheduler tests. The
workspace report tests use synthetic inputs. The public-repository
distribution tag test uses a mock identity and an exact request count.
These tests do not establish live provider or full CLI parity.

The extraction destination port checks the native ENOTDIR response before
the callback. The path is included in its message. The JavaScript debug
logger has no counterpart in this test. The Unix directory-link case
also checks that the callback is never entered.

The two linked-name cases test the normalized read-only projection. A real
install still rejects the malformed input, as does the checked preview.
Attestation output uses separate counts and opt-in JSON details. The optional
Sigstore provider requires an explicit trust policy. The output tests do not count as
full upstream attestation coverage.

The unresolved user auth variable case exercises an in-memory repair
preview. It cannot send or persist a placeholder. Ordinary repair still
rejects migration when an environment variable is missing.
The peer omission port checks installed locations against the saved lock
and checks timer pairing and 31 completion names. [Linux at 8d5192ff](https://github.com/mkusaka/modpkg/actions/runs/52245075593/job/161563149210)
passed 4,337 Nextest cases, including four legacy login flows over loopback
TLS with a pseudo-terminal, and 63 pinned reference tests. The same job
reported separate archive exit and workspace command differences. Legacy login and profile password changes now use terminal prompts with echo
disabled. The profile tests inject prompt and registry callbacks and check
confirmation retries, cancellation, request fields and output redaction.
Live account changes are not part of the test suite.
The OIDC utility tests use injected identity and registry responses. They
cover transient config and option restoration. Tag tests record mock HTTPS
GET, PUT and DELETE requests through the scoped header resolver. The native provider is restricted to explicitly selected npm HTTPS uploads. The publish policy tests use synthetic exchange and visibility
responses and remain listed as differences until the CLI performs the full
publish operation. Omit tests replay anonymized flag distributions with synthetic
registry responses.
The placement inventory now checks all 75 generated tests against the
numbered placement and error snapshots, including three repeated titles.
All 75 have mappings, including recursive force and legacy-peer variants.
Passing the mapped tests on each platform remains a separate check. The install
script matrix now covers local, optional, global and linked modes.
The lockfile matrix checks 29 snapshot names. External packages require
explicit fixture authorization. The tap-with-yarn-lock case uses 393
project and dependency manifests and compares the regenerated Yarn lock.
The Git clone ledger distinguishes Windows and POSIX for both repositories,
two shallow settings and seven refs. Platform-specific entry points require
passing results from both platforms in the combined job.
[Native policy and CLI dispatch](https://github.com/mkusaka/modpkg/actions/runs/52256835372/job/161600897249)
matched the approved install event in recording mode. Real installation
still rolls back before a malformed manifest can run a script. The same
job checked 503 spellings against npm resolution, covering 68 commands,
56 aliases and 64 ambiguous spellings. It also verified the fallback
diagnostic on an issuer error without a message.
Five more sites are explicit skips. Two are ESM fixtures. Three are
conditional Windows shim branches, including repeated skip labels and
a runtime-dependent reason. They cannot all occur together. Neither
pending titles nor skips count as passing ports. The matrix separately
requires Rust regression coverage for each of the five sites. Git Bash cwd
checks do not establish Cygwin behavior. WSL remains outside that check. The inventory checks
site identity and partial counts. The expansion of each loop is manually
reviewed against its pinned source and shown by `--pending-details`.
Outside registered tests, 81 of 81 module calls and 42 of 42 helper
calls have Rust selectors across 22 mixed files. Test execution and
assertion equivalence are checked separately from these selector counts.

The [mixed-file scan](https://github.com/mkusaka/modpkg/actions/runs/52257520430/job/161603158074)
found 81 module-level calls and 42 helper calls across 22 files with
registered tests. Count these as source locations only. Some are repeated
in loops. The module ledgers bind each call to its revision, line, column,
method and Rust test selectors. The Nextest evidence check includes them
separately from registrations and parent calls.

The 419 suites and 32 files without recognized
registrations require separate accounting.
Use `--suite-details` to inspect possible TAP assertions owned by a parent
registration. Child tests are excluded from their parent's call list.
These are static call sites, including unknown methods on recognized TAP
receivers. Aliases, computed properties and indirect helpers can escape
detection. Neither a call nor its absence proves suite equivalence.
Excluding fixture creation leaves 214 candidate calls in 38 parent suites.
[Suite mappings](tools/suite-ports.json) link 214 calls to Rust tests.
The profile setter checks the submitted full name for ordinary, JSON and
parseable output using an isolated registry. Both the initial and reparented
tree snapshots check both metadata modes.
The profile retry checks use injected prompts and an offline callback.
The CLI can now change profile passwords and two-factor settings.
Two-factor changes require a terminal, an explicitly selected trusted
HTTPS registry and bearer credentials. Tests use synthetic responses.
All candidate calls have test targets. Execution is tracked separately.
For the 185 calls mapped at 58fd5fe, Linux Nextest logs contained passing
results for all 109 distinct Rust targets. On Windows, 106 targets passed.
The other three use Unix-only fixtures in flags_actual, reify_workspace_fixtures
and git. This leaves 174 calls with all targets observed on Windows.
CI runs `python3 tools/port-results.py target/port-nextest.log` after Nextest.
It reports literal sites, dynamic cases and parent calls separately.
The mapped-tests job combines Linux, Windows and macOS evidence for
one commit. Each runner reports the digest of its ordered groups and
the indexes that lacked complete passing evidence. A group must match
all of its required targets on at least one OS. Missing runners, mismatched
ledgers and groups missed on every OS fail the check. The two compile-fail
examples remain separate source-line checks. A passing matrix does not
prove execution of each individual assertion inside a parameterized test.
The inventory job validates each matrix's reviewed case count against
the pinned input. A shared Rust test can exercise several inputs. It only counts a group
when all targets match unique passing names for that crate and test binary.
Module mismatches, unobserved tests, ambiguous names and compile-fail doctests
are listed separately. The log does not show which assertions ran inside a test.
Each selector includes the pinned revision, registration, call position
and method. The validator rejects stale and duplicate selectors. Unmatched
calls include graph snapshots, advisory inputs and extraction logs.
The CLI command inventory uses registered topics and observable behavior
in place of JavaScript files and prototype introspection. A partially mapped group stays in the pending
report when its known expectedCases total exceeds the reviewed cases.
The 68 command-loading cases check native dispatch, usage, descriptions,
parameters and workspace metadata. JavaScript prototype and async-function
reflection have no Rust equivalent. These checks do not establish that all
documented options or completions run.
The overlapping peer matrix currently covers 25 of 25 inputs. The selector matrix has
158 local, 16 outdated and seven advisory inputs. Advisory selectors use
an injected data source in Arborist and the bulk audit client in the CLI. Strict patch rollback covers both
new and overwritten generated patches. Unregistered custom paths still
fail with EEXIST.
Registered patches are tested for byte-exact rollback, including non-UTF-8 data.
The config matrix covers 14 of 15 fixtures, including user-layer round trips
with synthetic values. Placeholder migration remains excluded. The empty
config case uses an HTTPS test scope for in-memory validation.
The inventory job uses `--pending-details` to report each outstanding site
with its source revision, registration kind, line, column and partial cases.
[Known differences](tools/port-differences.json) can point to related Rust
assertions without treating them as equivalent. The inventory rejects
stale exceptions when a pin, title, location or registration kind changes,
or when a full mapping replaces them. The compact `--pending` format is
unchanged.

Direct TAP skip and todo sites are also reported separately without subtracting
them from either denominator. Of the 32 files, 28 exercise direct assertions
and 4 are helpers in `tools/top-level-ports.json`. The [validated inventory](https://github.com/mkusaka/modpkg/actions/runs/52262534222/job/161619684164)
tracks 196 standalone calls
by pinned revision, line, column and TAP method. This includes two child-process
invocations. Their Rust counterparts use injected platform and PATH inputs.
A mapping is a reviewed correspondence, not a
count of passing tests. Validate all Rust targets on the OS matrix. Keep
unmapped and generated cases visible until their assertions have been audited.

For the peer omission fixture in Arborist reify.js at line 268, the
[Rust replay](crates/arborist/tests/ideal_peer_fixtures.rs) checks
installed nodes, lock metadata and the full list of 31 completed timer
entries. It rejects unpaired start and finish events. The comparison checks
the names and counts, not elapsed times or the order of concurrent calls.

Some ports cover library behavior before CLI integration. The notification
renderer has no startup network hook. The event adapter can now interrupt
staged reification. Tests cover six rollback boundaries and the commit
boundary for clean and upgrade installs. The Unix CLI defers SIGINT, SIGHUP and SIGTERM through cleanup. Windows registers a scoped console handler for Ctrl+C and Ctrl+Break.
The [live interruption check](tools/interrupt-install.py) holds back a
loopback tarball while a real install owns the staging directory. It
requires preservation of the previous modules and both locks. A local
Linux run observed the original terminating signal for SIGINT, SIGTERM
and SIGHUP with empty output and no staging or backup directories left.
The Unix guard restores the default handler and raises the signal again
after cleanup. On Windows each event uses an isolated console containing
only the driver and mod. The Windows check requires a signal diagnostic.
Structured error reports do not yet drive every exit path. Global update
planning supports nested repairs in the Arborist API. An unqualified
global CLI update can stage missing and changed leaf dependencies of a
current package. Only replacement paths are selected for rebuild. For a complete bin-free
tree with scripts disabled, update-all may replace the whole package when
the fresh ideal parent has integrity and the installed parent lacks it.
[The original comparison](https://github.com/mkusaka/modpkg/actions/runs/52274551722/job/161660015600)
found that npm discarded local edits in this situation. Both complete prefixes including conflicting nested versions passed on d6e7c2e2. [Named updates at eaa0a703](https://github.com/mkusaka/modpkg/actions/runs/52288430020/job/161706731771)
matched npm on dry-run, missing and invalid direct leaf repairs and
retention of an older satisfying sibling. The nested case now checks
incoming edges by source and request after hoisting. When a package has no node_modules entry, matching dependency
specifications and no installed integrity, an update with scripts disabled
can replace the parent and restore a complete missing branch. The regression
checks a hoisted dependency and a conflicting nested version, both in
preview and on disk. The full replacement discards edits to the parent.
Named updates can also carry forward satisfying leaf siblings, including
older allowed versions and edits. A failed sibling transfer restores the
parent and already moved directories. For named updates with scripts
disabled, the retained set can include packages whose production requests
still resolve to the same hoisted siblings. The [prefix comparison](crates/cli/tests/ideal_global.rs)
checks dry-run output, a missing two-package branch, local edits and an
older satisfying hoisted dependency. Missing hoisted production leaves
can be restored together or alongside a missing direct branch. The
comparison checks the order of multiple additions in JSON output.
Missing hoisted production branches use the same physical-depth and
English path ordering as Arborist's dependency queue. Each new location
is staged once, even if requests share a target or form a cycle. The
comparison checks eight graph shapes, including fan-out, a diamond,
two independent branches, an existing satisfier and a four-package
chain. Five additional cases combine a missing direct package with
retained siblings and their transitive requests. The direct parent
is processed ahead of siblings, including shared branches. Tests check
exact addition order, preserved edits and full prefixes.
If a direct version is missing while a conflicting version is physically
nested under a retained sibling, the sibling can move with its terminal
children. Existing shared requests must resolve to the same locations.
When the registry offers a newer owner with identical requests, a named
update can retain the older satisfying owner and its edits. If children
must be transferred, the staged and installed owner manifests are checked
against their respective versions before publication. In the reverse
case conflicting direct leaves can stay in place while their other
versions are staged below retained siblings. Each owner may receive
multiple terminal children in a missing or partially populated directory.
Existing nested leaves must still satisfy the same requests. A comparison
with a newer registry version checks that older satisfying files and edits
survive both one and two additions. A failed transfer rolls back each
added leaf without replacing existing children.
The comparison checks five retained packages and three additions across
two owners. npm sometimes visits the owners in reverse order. Both mod
reports must match a fixed JSON order. Failure tests cover rollback after
the first and second attachments. Publication
rechecks directory membership, declarations and source markers before
moving any sibling. For complete direct registry leaves at the same
versions, update-all checks Arborist's source and binary diff with
scripts disabled. It can restore a missing nested executable while
replacing packages without installed integrity. Undeclared entries
prevent this extra replacement. In the two-leaf comparisons with and
without an executable, npm returned the sibling events in different orders between preview and
publication. The test accepts both orders for that pair and checks every
field. Both mod reports must equal the full expected JSON in fixed order.
A named update can repair multiple missing executables while retaining
owned launchers, satisfying siblings and their edits. With bin links
disabled, only previously owned launchers of retained packages move.
A direct repair can coexist with a separate nested conflict. Shared
requests that already accept the installed version must still accept
the replacement at the same location. The global suite compares an
npm-installed prefix with edited shared dependencies as well as manual
fixtures. The command parity workflow runs the entire suite with the
pinned npm oracle.

For a single invalid direct owner in a complete, flat, bin-free registry
graph, [PlaceDep](crates/arborist/src/place_dep/retire.rs) computes the
private dependency set with Arborist's `gatherDepSet` algorithm. The
replaced parent no longer counts as an outside consumer. A valid request
from a retained sibling protects a shared dependency and its descendants,
including cycles. The CLI rechecks the installed source markers and
the replacement archive's name, version and declarations before moving
the parent. In 54 local npm 12.2.3 observations of the three-sibling
private chain, all six child event orders occurred. That fixture keeps
the parent first and compares complete child records. Both native
reports must match the same fixed order.

With scripts enabled, same-version updates can refresh plain standalone
packages. A named update can also keep edited siblings in a complete
graph while refreshing its parent. In local comparisons starting from
npm-installed prefixes, all three named graphs (standalone, one child
and a shared child) matched the pinned CLI on both long JSON reports,
file contents, modes and link targets. Update-all also handles a complete
set of same-version, script-free direct leaves. The CLI checks for
declared and implicit install hooks and rechecks the extracted manifests
before publication. A hook omitted from the packument must cause the
new script-free path to abort without running it or modifying the prefix.

Named updates with scripts enabled also repair missing, script-free
registry dependencies at flat locations, including scoped packages. The CLI checks each
production request, counts a shared addition once and validates every
staged manifest before replacing the parent. The
[global update tests](crates/cli/tests/ideal_global.rs) exercise these
cases with `MODPKG_NPM_ORACLE`. Local comparisons starting from npm
12.2.3 installations matched the complete prefix and both
`--long --json` reports for 11 missing-dependency graphs (three single
leaves, four grouped or shared requests, and four chains or cycles).
A separate `--ignore-scripts` chain with a missing `node_modules`
directory also matched reverse placement order when path order differed.
For both single and grouped repairs, an install hook omitted from
registry metadata aborted publication and left the prefix unchanged.

In three more local runs the registry started offering a newer
satisfying version after the npm install. A named repair retained the
older sibling and its edits in the direct, hoisted and shared cases.
By contrast, update-all refreshed an existing sibling when restoring
a missing direct or hoisted dependency. Both reports and the complete
prefix matched npm in those two cases and with no installed children.
For complete graphs, npm also changed sibling event order across
runs with shared, hoisted or cyclic requests. The tests compare the
parent first and every child record, and require the native preview
and write to follow one fixed order.

A further 32 local comparisons began with npm 12.2.3 installs containing
scoped packages. These covered missing directories, new and existing
scopes, retained edits, shared requests, complete trees and
`--ignore-scripts` (18), older satisfying versions under named updates
(2), scoped owners (4), and transitive requests in complete or partial
trees (8). Both reports and the complete prefix matched for all 32.
The CLI checks membership and reachability before moving packages,
rejects linked scopes and rolls back prior transfers on failure.

Twelve more upgrade comparisons matched both reports and the complete
prefix. Two were scoped offers, eight covered an unscoped direct owner
with scripts enabled and disabled, and two upgraded an unscoped
transitive dependency. npm sometimes reverses sibling order on the
last two graphs. Tests accept only the two observed npm reports and
require a fixed order for native preview and write. Each upgrade checks
the installed and staged manifests against their own versions.

When a single direct production dependency was outside its declared
range, npm replaced both the parent and the invalid child. Eight local
comparisons matched for named and update-all requests, scoped and
unscoped names, and both script settings. Hidden install hooks in the
archive aborted the script-free path without changing the prefix.

In eight additional comparisons, the invalid leaf had a valid sibling
or a missing request beside it. The complete prefix matched in all
eight. Both reports matched exactly in seven. For a scoped invalid
child beside an installed sibling, npm changed the order of those
two records between preview and write. Tests compare both observed
orders for npm and enforce one fixed native order. An unexpected
install hook on a missing sibling left the prefix unchanged.

Another 28 npm-installed prefixes covered invalid leaves with a newer
sibling offer (4), shared requests (4), hoists (4), a newer owner (2),
and a broader owner range (2), plus ignored-script cases with valid
siblings, missing siblings or hoists (12). Every dry run left the
prefix intact and every final prefix matched. Both long JSON reports
matched exactly in 23 cases. In the other five, scoped update-all
reports differed only in sibling order. The tests require deterministic
native output and compare npm against the observed full reports.

Four further named updates combined an invalid leaf with a valid
shared or hoisted sibling. Both edits on the owner and valid sibling
survived while the parent and invalid child were replaced. Six more
comparisons covered a missing private leaf below an owner whose
request conflicted with the direct version. Named updates preserved
the owner when its dependency directory was absent or empty and
when a newer owner was available. Update-all refreshed the parent
and both direct packages with scripts enabled and disabled. All ten
npm-installed prefixes and both reports per case matched. The tests
also cover rollback into an empty directory and hidden install hooks
on the private package.

Thirteen further npm-installed prefix comparisons covered a newer
owner with a missing private child (1), a pair of private requests
with one or both children missing (4), identical private requests
under two owners (2), and complete private subtrees (6). Every
prefix matched. Both reports matched exactly in ten comparisons.
In three update-all cases npm returned another sibling order.

For two update-all fixtures with three direct siblings, 70 npm dry
runs with both children missing and 158 with one child missing showed
all six sibling orders in each fixture. Tests compare complete records,
keep an existing private change immediately after its owner, and require
one fixed native order for both preview and write. The private additions
remain in the same order in every accepted report.

With a scoped owner and two missing private children, 179 additional
npm previews produced all six sibling orders. In two orders the
unscoped siblings both preceded the owner. Each occurred once.

The [global prefix matrix](tools/global-prefix-parity.py) starts from
45 npm installations per run. Each of nine layouts or registry
changes runs with an unscoped pair, only the owner scoped, only the
child scoped, a shared scope and two different scopes. The runner
edits installed files, copies the same prefix for each engine, then
checks named and update-all previews and writes. The loopback
registry serves the same version offers for raw and encoded names.

One Linux debug build passed all 160 comparisons for the first
eight layouts with Node 24.24.0 and npm 12.2.3. Half ran with
scripts enabled and half with `--ignore-scripts`. Every preview
preserved the prefix, and every write matched npm on paths, file
bytes, modes and symlink targets. Both reports matched exactly
in 125 comparisons. In 35, npm visited the direct siblings in
another order for at least one report. The runner checks complete
records in either observed npm order and requires one deterministic
native order. These fixtures contain no install hooks. Archive-only
hook rejection is tested separately in Rust.

The ninth layout combines an invalid direct version with newer
satisfying offers for both the owner and its private child. A second
build passed all 20 comparisons for this layout and 40 further
comparisons with just one of these offers. Every prefix matched.
Both reports matched exactly in 44 comparisons. In the other 16,
npm varied sibling order. Named repairs preserved both edited
copies while update-all published the new offers. A separate
`--jobs 2` replay passed all ten script-enabled comparisons of the
ninth layout.

On Unix, a dangling global link with an already normalized relative
target produces a versionless change record. Four local comparisons
also matched npm's relative rewrite of an absolute link to a missing
entry in the physical directory or its parent. Eight more comparisons
covered relative paths with redundant dot components in these two
directories. Dry runs never change the link. The write rechecks both
the old link and target absence.
A sole unscoped child link to an absent file in the same physical
package now produces a change from an unversioned entry to a registry
version. Four npm-installed prefixes matched both reports and the
complete prefix for relative and absolute links. The original link
text and destination absence are checked again at publication. The
write replaces the link and never creates its destination.

Eight more npm-installed prefixes checked two broken links and a
broken link next to an edited sibling, with and without scripts.
Every prefix matched. npm reported the two links in reverse order
in one named write. A named repair preserved the installed sibling's
edit, while update-all replaced it. These repairs require flat,
unscoped, script-free leaves. Other absolute spellings, external
dangling children, deeper conflicting branches and mixed
script-enabled repairs remain open.

Link preflight covers existing sources and validates save targets
before requesting absent registry names.
Missing bare names use the global staging path with the project's script
policy. Registry versions, ranges and tags apply when the named global
package is absent. An installed name is reused, matching the pinned npm
link implementation. Identical requests collapse. For a missing name, a tag takes priority
over version and range requests. Otherwise the last non-wildcard request
wins. Conflicting distinct tags are rejected before installation since
upstream order depends on asynchronous resolution. Multiple missing registry names are staged together. An unavailable
second package leaves neither the first package nor its binaries installed.
The staging directory now survives through local linking and manifest
saves, even for one missing package. A late conflict rolls back manifest
edits and new links before retiring newly published registry entries.
The rollback checks top-level metadata, not concurrent edits inside
package subtrees. Source executable changes and empty parent directories
can remain. The Emacs viewer uses an
escaped Lisp string and the upstream literal spelling remains unmapped.

The inventory workflow separately validates 26 CycloneDX and 16 SPDX
snapshots against the pinned schemas. The Rust tests preserve the native
producer identity. The two schema validations run in Python and do not
count as Rust ports.

Run these commands from the repository root for the current inventory.
The JSON report includes individual cases and the Rust tests that cover them.

```sh
python3 tools/porting.py --fetch --upstream ../upstream
python3 tools/test-ports.py --upstream ../upstream --check-roadmap
python3 tools/test-ports.py --upstream ../upstream --json > test-inventory.json
```

See [test port review](tools/test-ports.md) and the
[live inventory workflow](https://github.com/mkusaka/modpkg/actions/workflows/ports.yml).
Update this roadmap with evidence when closing a gate. Record the tested
revision and any exclusions when reporting a result.

### Linked installations and extraction reuse

The isolated store uses SHAKE256 keys. The Linux comparison in
`tools/linked-parity.py` covers nine transitions, including strategy changes,
omissions, clean and repeated installs, with exact files, modes, link targets
and both locks against npm 12.2.3. Two additional Rust fixtures exercise
explicitly authorized external leaf directories from root and workspace
requests. The new external fixture checks two explicit installs with
ignored scripts. External dependencies, executable links and enabled
install hooks still need coverage. Lifecycle tests cover recovery after a failed script, including
each failed directory restore and the original error.

In a three-run Linux debug comparison with mixed integrity expressions
(12 packages, two unique archives, 64 extra 8 KiB files each), extracted
cache reuse reduced median block outputs from 17,840 to 15,760 cold and
16,648 to 14,568 warm. Cold GETs remained at two and warm GETs at zero.
All trees matched. Timing results are too noisy for a speed claim.

### Additional Phase 4 and 5 checks

Local registry tests cover declarative package extensions during resolution,
lockfile v4 persistence after removal, frozen installs, implicit updates from
an existing tree and linked store reuse. Explicitly trusted JavaScript
extension files have a separate library loader and an install API.
The latter returns a public v4 lock to the caller and preserves the extracted
manifest. Registry replay verifies original pins before restoring transforms.
A changed function triggers a fresh resolution. The linked replay test checks store and link annotations on a full rescan. The CLI does not automatically
execute these modules. Registry mutation tests for stage use disposable
loopback servers and exclude production authentication. The Rust command
parser checks npmrc keys for commands using the shared option parser and
installation configuration. Other command-specific parsers still need review.

Pruning an ordinary registry tree can recover an absent public lock before
omitting development dependencies. A fully pruned installation gets an empty
hidden lock. Partial registry trees reuse public v2/v3 lock metadata only when the retained
packages match. Linked trees and mismatched declarations remain uncached.
A direct rebuild outside the root requires a caller-selected canonical
sibling through the library API. Blanket lifecycle approval alone does not
authorize crossing the project boundary. Windows bin
cleanup preserves unrelated files, including foreign plain .cmd files.

Git executable discovery uses absolute PATH entries and looks for git.exe
on Windows. Relative search paths and script shims are outside this subset.
The generic Git runner takes trusted application arguments only.

FilteredDiff exposes package actions across actual and ideal selections.
FilteredDiff::branches exposes nested actions, promoted children, unchanged
locations, removals and leaf actions. Reify observes patch removal for its
dependencies lifecycle. Full diff-driven staging is still pending.
Git dependencies installed from pinned checkouts use the native packlist
even when scripts are disabled. CLI Git preparation remains separate.

Peer group placement is checked against 50 upstream decisions, including
conflicting children. This reporting API operates on preloaded trees.
Directory exec reuses verified local links for implicit and directory-only
--package and --call requests. Shell wrappers stay private to each invocation.
Mixed registry and directory requests still use temporary directories.

The load-actual fixture matrix covers 28 of 28 ordinary cases and both
alternate-root cases. External inspection requires explicit package paths.
The legacy install-types comparison projects 34 package locations and
checks versions, registry identities, resolved URLs and link targets.
The CLI does not install legacy links pointing inside node_modules.
Provenance previews use an injected verifier in tests. Live signing and
verification still need end-to-end evidence.

### Linux process startup

[Release probe on a188659](https://github.com/mkusaka/modpkg/actions/runs/52240395334/job/161548294932)
measured 31 fresh processes per case after two warmups on Linux x86_64.
The executable was 23,913,128 bytes. Median / p95 in milliseconds were
1.116 / 1.169 for version, 1.130 / 1.182 for help, 1.393 / 1.595 for
install help and 1.864 / 2.043 for an empty offline install.
These are baselines for PERF-016. They exclude the JavaScript launcher.

### HTTP negotiation and fallback

[Linux loopback transport run](https://github.com/mkusaka/modpkg/actions/runs/52241138229/job/161550652222)
measured ten pairs per condition. With UDP available, HTTP/2 and HTTP/3
medians were 3.91 and 4.95 ms. On the TCP-only endpoint, HTTP/2 took
4.27 ms and the HTTP/3 attempt with fallback took 53.79 ms. This
experiment uses curl and Caddy. Native registry transport remains unchanged.

### Edge resolution allocation measurements

[Baseline bd88df8](https://github.com/mkusaka/modpkg/actions/runs/52241574345/job/161552029866)
and [e9919f5](https://github.com/mkusaka/modpkg/actions/runs/52241746020/job/161552578859)
ran the same inventory probe. Edge resolution now walks stable inventory
indices and reuses one candidate path. Reloading 4,000 requests across
2,002 nodes reduced allocations from 18,001 to 8,001, reallocations from
5,102 to 2 and requested bytes from 1,070,050 to 165,597. Both reloads
retained zero additional bytes. Fresh virtual loading requested 6,520,855
bytes instead of 6,668,798, with one extra reallocation. These measurements
do not establish a wall-clock speedup.

### Trust and launcher differences

The registry key selector accepts authenticated TUF targets from an injected
provider. A missing target permits a warning and direct lookup. Refresh and
parsing errors stop selection. The optional sigstore-tuf feature supports a production
provider. Offline fixtures do not establish live mirror interoperability.

[Dispatch checks on fbc23946](https://github.com/mkusaka/modpkg/actions/runs/52256623492/job/161600198077)
cover npm and npx path selection, argv and prefix errors with registered
native handlers. The packaged launcher starts only mod. No npm JavaScript
is loaded. The four reify ports record Git dispatch, invalid-source
warnings and host replacement, using the pinned archive for extraction.
Live required invalid dependencies still stop validation before writes.
The scoped alias test separately exercises a real loopback download and
retains the prior tree on integrity failure.

### Release profile comparison

[Linux 0276600](https://github.com/mkusaka/modpkg/actions/runs/52240725542/job/161549334596)
trained PGO with a separate 16-name fixture, then measured five repetitions
with 48 names across two scoped registries. Cold / warm medians were
47.134 / 28.039 ms for the baseline and 44.037 / 26.145 ms with PGO.
The binary shrank from 23,823,216 to 23,091,896 bytes. Version and help
startup showed no material improvement. The separate jemalloc trial
increased both latency and peak RSS for the unscoped inputs. The runner
had no BOLT tool pair. No release defaults changed.

[Real builds at ecc99e5](https://github.com/mkusaka/modpkg/actions/runs/52241138263)
passed for actions/checkout, typicode/lowdb and the Homebridge plugin template.
Token listing preserves the upstream parseable column order and human row
separators. Credentials, full keys and network ranges remain redacted.

[Reusing unchanged records on 4ca33bd](https://github.com/mkusaka/modpkg/actions/runs/52242196710/job/161554008572)
reduced the same reload to two allocations and two reallocations totaling
16,163 requested bytes, with zero net retention. The fresh virtual probe
was unchanged from e9919f5. The replay suite also exercised removal,
reordering and restoration of edges.

### Scoped identity publishing

The libnpmpublish entry point accepts an application-supplied exchange
provider and a named package. It checks destination and package identity,
uses temporary config, then rechecks the bound target before running hooks.
The Linux fixtures cover sequential PUTs, missing authorization and staged
POSTs with a loopback CA and synthetic identity responses. The CLI provides an npm-only CI transport. Automatic signing remains unavailable.

### Linux verification at e404659

[Nextest and CLI comparisons](https://github.com/mkusaka/modpkg/actions/runs/52241977575/job/161553310653)
passed all 4,310 tests and the separate 63-case oracle suite. The earlier
search and mixed boolean regressions passed. A subsequent differential
check found an extra INVALID field in global why output for a linked
directory. This run is not a green CLI gate.

[Linux BOLT experiment](https://github.com/mkusaka/modpkg/actions/runs/52242432138/job/161554762793)
on 4df337d compared the 23,933,296-byte ordinary release executable with
a 31,238,896-byte optimized binary. Across five scoped 48-name runs,
cold / warm medians changed from 34.638 / 17.717 ms to 34.832 / 17.122 ms.
The size increase and mixed timings do not justify a default change.

### Dual-run project checks

[3e844ba on Linux](https://github.com/mkusaka/modpkg/actions/runs/52242975628)
matched all 50,999 installed entries and both locks per project. Each
installation passed 128 checkout tests and 27 lowdb tests. Checkout
also matched 133 project entries after its build, including 20 changes.
Homebridge passed lint, build and synthetic registration on both installs
with 12 matching dist files. Husky was disabled. Homebridge install
scripts were disabled. These three inputs do not establish lifecycle
parity for the entire corpus.

### Login and scope verification

The legacy login prompt requires an interactive terminal and an HTTPS
registry. Test identities use a temporary local CA, a pseudoterminal and a
disposable user config. The first Couch login request and HTTP 404 web
fallback are implemented. Registry conflict retries and MFA challenges
remain open. No real account is used in the tests.

[15fdafe on Linux](https://github.com/mkusaka/modpkg/actions/runs/52243488998/job/161558130799)
passed the global file link tests, scope-based mutual TLS and the bare
authentication error case. Its three test failures read a deleted fixture
directory. The CLI comparison still differed on location overrides.
The lifetime and option changes in a9914f3 and 7bafccc require rechecking.

### Repeated extraction metadata

[Baseline 15fdafe](https://github.com/mkusaka/modpkg/actions/runs/52243488915/job/161558129660)
and [candidate a9914f3](https://github.com/mkusaka/modpkg/actions/runs/52243789939/job/161559085757)
used eight regular files and eight independent aliases on Linux. Private
source metadata calls fell from 136 to 72. The Unix cache captures the
original permissions once and uses an owner-only directory. Aliases
remain independent. No wall-clock improvement was demonstrated.

One registry-fetch auth case remains in
[port differences](tools/port-differences.json). The Rust client
does not expand a path-scoped identity to a whole host or transmit
credentials over cleartext HTTP.

The linked and workspace reify audit snapshots passed in [the focused run](https://github.com/mkusaka/modpkg/actions/runs/52250078445/job/161579065684).
That run also identified public lock and manifest differences in the exec cache.
[The follow-up comparison](https://github.com/mkusaka/modpkg/actions/runs/52250482604/job/161580371398)
passed for cold and offline exec cache manifests, public and hidden locks, and
single-branch audit repair. Multiple and mixed branches now have separate
tests. The selected workspace comparison is recorded below.

[Interactive profile checks](https://github.com/mkusaka/modpkg/actions/runs/52250829259/job/161581466519)
passed with a local TLS registry and synthetic prompts. Configured OTP,
invalid challenges and already-active mode have mappings. [QR rendering and pending enrollment](https://github.com/mkusaka/modpkg/actions/runs/52251279276/job/161582891187)
passed with synthetic challenges. The test compares the complete output with the
upstream mock QR placeholder and checks native rendering separately.
[Basic login migration](https://github.com/mkusaka/modpkg/actions/runs/52253521991/job/161590123347)
now covers an encoded login, separate fields, unsupported bearer tokens
and a challenged mode change. The CLI asks for confirmation in the terminal
before switching login methods. The same job failed on additional exec options.
The same run found a save-exact environment override difference in exec.

[Linux replay at 53249a80](https://github.com/mkusaka/modpkg/actions/runs/52249518795)
matched the previous 261 rows across 87 projects, including all 2,880,906
entries, 261 public locks and 256 hidden locks. The other five hidden locks
were absent on both sides. Scripts were disabled in this comparison.

[Selected workspace repairs and exec cache precedence](https://github.com/mkusaka/modpkg/actions/runs/52251401965/job/161583289098)
passed alongside the default registry Basic authentication case. The latter
checks the scoped header on the default registry URL without a network
request, then sends the actual package only to a loopback TLS fixture.

[The isolated publish suite](https://github.com/mkusaka/modpkg/actions/runs/52252100987/job/161585543273)
passed nine generated CLI cases covering fallback and missing authorization
across workspaces, malformed identity claims and failed visibility lookups.
The same job passed the signed registry key tests. It failed in unrelated
exec policy and local directory cache comparisons. No live publication or
external identity exchange was attempted.

[The CLI provider suite](https://github.com/mkusaka/modpkg/actions/runs/52252359866/job/161586387377)
passed 21 additional upstream cases with synthetic issuers and a loopback TLS
registry. These exercise the command with an injected transport and explicit
registry. The production exchange transport only accepts the public npm
origin. Automatic provenance signing, custom live issuers and implicit registry
selection remain separate gaps. This run also passed script approvals,
exec cache metadata and local directory comparisons against pinned npm.

[Staging and sequential exchange tests](https://github.com/mkusaka/modpkg/actions/runs/52252673012/job/161587378916)
passed. The newer publish.js:1540 mapping checks the mock issuer and
package exchange without an upload. It passed on Linux at d6e7c2e2.
With a CI identity, a direct directory publish preview can now request
a short-lived credential when --registry explicitly selects the npm
registry. The credential is discarded within that operation. Use --offline
to prevent requests. An implicit registry, workspace, stage or archive
preview cannot start an exchange. [The optional TUF provider](https://github.com/mkusaka/modpkg/actions/runs/52252673012/job/161587379235)
passed signed offline fixtures and Clippy. This verifies registry key
retrieval separately from provenance and bundle verification.

[The focused CLI comparison](https://github.com/mkusaka/modpkg/actions/runs/52253713124/job/161590744403)
passed the initial eleven npm x argument cases, eight npx rewrite cases and
structured revoke output. JSON and parseable reports identify the revoked
records only after the batch succeeds. Active listings and previews still
mask full identifiers. The remaining token differences are tracked separately.

[Linux at df0c2e7b](https://github.com/mkusaka/modpkg/actions/runs/52252673036/job/161587379973)
passed 4,462 Nextest cases, 63 pinned reference checks, Clippy, doctests,
packed CLI and monorepo comparisons. This is a Linux result, not the combined
cross-platform coverage report.

[The audit fixture replay](https://github.com/mkusaka/modpkg/actions/runs/52254341250/job/161592768582)
passed nine attestation reports, TUF refresh failure and the legacy key
lookup. The upstream tests mock Sigstore verification. Rust checks the
supplied bundle bytes, requests, output and status with the same mock
boundary. The keys endpoint error diagnostic failed on this revision.
[All twenty npm x switch checks](https://github.com/mkusaka/modpkg/actions/runs/52254238484/job/161592428209)
passed before extending coverage to interleaved switches.

[The follow-up verification job](https://github.com/mkusaka/modpkg/actions/runs/52254486837/job/161593238719)
passed the keys endpoint error check, 25 CLI signature tests, the supplied
bundle tests and Clippy with the optional feature. The attachment fixture
uses a signed npm bundle with its expected certificate issuer, workflow
identity and artifact digest. This does not establish automatic signing.
