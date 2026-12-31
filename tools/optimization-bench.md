# Optional runtime and compiler experiments

Run these from the repository root with Python 3.12+, Node 24, Ohm first on
`PATH` and the npm 12.2.3 oracle from the README.
The local commands use trusted binaries and temporary loopback registries.
Hosted project preparation also fetches the pinned repositories and npm
packages. No experiment changes the published release or default allocator.

```sh
oracle=target/oracle/node_modules/npm/bin/npm-cli.js
work=$(mktemp -d)
export CARGO_TARGET_DIR="$work/target"
python3 tools/optimization-bench.py doctor
cargo build --offline --locked -p modpkg-cli --bin mod
cp "$work/target/debug/mod" "$work/base"
python3 tools/optimization-bench.py allocator "$work/base" "$oracle" --count 48 --runs 3
```

Each JSON Lines report starts with file hashes. In the sample records,
`baseline` identifies the control, `mod` the candidate and `npm` the reference.
The shared `bench.py` fixture removes node_modules before every run. Cold
trials clear the application cache. Warm trials reuse that cache offline.
The harness checks installed tree snapshots against npm, including the
hidden lock, preserves the public lock and requires one cold request per
unique archive and zero warm requests from both mod variants. Lifecycle
scripts are disabled. Discard incomplete reports on a nonzero exit.

### Linux release comparisons

The Linux release compiler comparisons workflow runs on manual dispatch
and changes to its workflow or driver on main. The Linux runner needs
Cargo with the matching llvm-tools-preview component, Python 3.12 and
the pinned npm CLI. All candidate binaries and profiles live in a fresh
temporary directory. The comparison does not publish binaries or change
the production compiler or allocator settings.

```sh
python3 tools/release-optimizations.py "$oracle" --runs 5
```

The driver checks for a system jemalloc and a matching pair of BOLT tools.
A missing tool is reported as skipped. A failed experiment is an error.
Allocator comparisons use 12 and 48 packages plus the two pinned
offline projects when their caches are supplied. PGO uses an explicit host
target to include target dependencies and exclude host build scripts and
proc macros. Both PGO and BOLT train on 16 names with eight unscoped
archives, then evaluate 48 distinct scoped packages from two loopback
registries. The independent startup probe also compares exact stdout and
stderr over 31 launches after two warmups per command. Timings include
process startup. These experiments do not establish production speedups.

The workflow passes `--seed-projects` for separate real-project PGO
training and evaluation. This downloads the pinned Git revisions and
checks both input hashes before an npm ci with scripts disabled seeds
the dedicated caches. Each timed real-project replay runs offline.
For pre-existing caches, pass `--projects /path/to/inputs` instead.
Supply the two reviewed files and a dedicated pre-seeded `cache/_cacache` for each
project, in `typicode/lowdb/` and `actions/checkout/` respectively.
The pinned project harness checks the input digests, npm tree and locks
with scripts disabled and offline mode enabled. Only lowdb trains the
compiler. For evaluation, the driver passes `--baseline` to the project
harness. One untimed round checks npm and both binaries. Each measured
round runs npm and then the two native clients in alternating order. Each
client uses its own seeded cache and home and a fresh project directory.
The driver rounds the number of checkout repetitions up to an even number
so each native client runs first equally often. This balances six native
pairs with the default settings. Each installation must match the original
npm snapshot including the hidden lock. The JSON report includes both
binary hashes, ordered samples and the median of per-round differences
(candidate minus baseline) for elapsed time and peak RSS. This pairing
applies only to offline replay.

## Performance status

This table tracks the [Phase 6 evidence requirements](../ROADMAP.md#performance-backlog).
Each link identifies a workload and its limits. A measured change may
still have a restricted production path. The experimental rows preserve
the existing defaults. Results come from the revisions named in each
report. A single platform profile does not cover every host or project.

### PERF-P0

| ID | Production scope | Evidence and limits |
| --- | --- | --- |
| PERF-001 | Per-install cache and optional Linux [verified staging](#descriptor-based-candidate) | [Four verified aliases](../ROADMAP.md#perf-001-and-perf-002-experiments) and [cache bounds](#temporary-extraction-limits-perf-001). [Cross-process replay](#cross-process-replay-perf-001) validates an isolated snapshot. No extracted data is trusted across invocations. |
| PERF-002 | Linux copy-on-write with ordinary copy fallback | [ext4 and XFS trials](../ROADMAP.md#perf-001-and-perf-002-experiments) checked clone counts and mutation isolation. Filesystem support varies. |
| PERF-003 | Concurrent fetch | [Delayed transfers](#delayed-fetching-and-offline-extraction-perf-003-and-perf-004) checked request peaks under five explicit limits. |
| PERF-004 | Concurrent extraction | [Offline replay](#delayed-fetching-and-offline-extraction-perf-003-and-perf-004) checked worker limits and CPU use. Timings include verification and installation. |
| PERF-005 | Overlapping fetch and extraction | [Private buffering](#in-flight-registry-archives-perf-005) and [failed batches](#release-rollback-and-retry-accounting-perf-005-and-perf-008) covered integrity, cancellation and retry. |
| PERF-006 | Request coalescing | [Mixed SRI requests](../ROADMAP.md#perf-006-experiment) fell from four to two. [Queued callers](#queued-registry-identities-perf-006) check separate identities and failures. |
| PERF-007 | Reusable connections | [One and two TLS origins](#tls-and-scoped-registry-pools) used one connection per origin in serial mode and zero during offline replay. |
| PERF-008 | Restricted partial publication | [Direct edits](#incremental-dependency-edits-perf-008) can retain verified siblings on Linux and capable macOS volumes. Flat edits can create new scopes. Nested dependency changes use whole-tree staging. |

### PERF-P1

| ID | Production scope | Evidence and limits |
| --- | --- | --- |
| PERF-009 | Fewer filesystem probes | [Inventory walks](#listing-installed-trees-perf-009) and [scoped publication](#scoped-metadata-probes-perf-009) count selected syscalls separately from timing. |
| PERF-010 | Bounded worker selection | [Delayed load tests](../ROADMAP.md#perf-010-worker-limits) show mixed throughput and RSS. [CPU affinity trials](#delayed-fetching-and-offline-extraction-perf-003-and-perf-004) distinguish request concurrency from CPU utilization. |
| PERF-011 | Workspace, lock and extraction memory | [Six same-host pairs](#same-host-workspace-memory-perf-011) reduced median peak RSS from 68,822 to 55,580 KiB for 10,129 nodes. [Strict review](#frozen-planning-and-script-review-perf-011-and-perf-015) measures allocation traffic separately. [Archive buffers](#archive-path-allocations-perf-011) reduced requested bytes for two directory layouts. |
| PERF-012 | Sharing keys in inventory indexes | [Repeated and distinct names](../ROADMAP.md#perf-011-and-perf-012-inventory-indexes) isolate allocation savings. [Ordered groups](#ordered-inventory-groups-perf-011-and-perf-012) reduced retained bytes for repeated names without increasing the distinct-name control. |
| PERF-013 | Lockfile parsing and rendering | [v2 and v3 snapshots](../ROADMAP.md#perf-013-lockfile-parsing) check allocation counts, ordering and byte identity. [Release timings](#lock-parsing-and-validated-reuse-perf-013-and-perf-015) isolate JSON parsing. |
| PERF-014 | Streaming integrity | [Bounded downloads](#in-flight-registry-archives-perf-005) and [known versus unknown lengths](#declared-archive-length-perf-011-and-perf-014) cover memory use. [Corruption checks](#release-rollback-and-retry-accounting-perf-005-and-perf-008) enforce rollback. |
| PERF-015 | Reuse within an invocation | [Matching and stale inputs](../ROADMAP.md#perf-015-through-perf-021) check invalidation and allocations. [Alternating reference loads](#lock-parsing-and-validated-reuse-perf-013-and-perf-015) compare fresh, matching and same-size stale locks. [Warm installs](#incremental-dependency-edits-perf-008) include startup and validation. |
| PERF-016 | Command startup | [Fresh process repetitions](#perf-016-release-startup) compare native output and startup. [Installed entry points](#installed-launcher-overhead) separately measure the JavaScript wrapper. |

### PERF-P2

| ID | Decision | Evidence and limits |
| --- | --- | --- |
| PERF-017 | Keep the system allocator | [Linux jemalloc trials](#perf-017-allocator) increased peak RSS on every project pair. Timing varied by workload. |
| PERF-018 | Keep PGO optional | [Paired checkout trials](#perf-018-profile-guided-optimization) showed lower median time and RSS in two Linux release runs. |
| PERF-019 | Keep BOLT optional | [Paired checkout trials](#perf-019-bolt) showed higher memory use. The larger binary also slowed cold synthetic installs. |
| PERF-020 | Keep the existing registry transport | The [curl and Caddy experiment](#perf-020-http3-negotiation) measured negotiation and fallback. A [native loopback comparison](#native-loopback-transport-comparison) covers fresh connections, pooled reuse and a UDP timeout. |
| PERF-021 | Retain platform-specific I/O paths | [Linux, macOS and Windows replay](#pinned-project-replay-on-three-platforms) validates installation bytes on each host. A [Linux snapshot probe](#linux-snapshot-streaming-perf-021) counts read and write calls on the streaming fallback. |

## PERF-016 release startup

Run `python3 tools/bench-startup.py target/release/mod` with an unpackaged
release binary. Each sample starts a separate process with fresh home and
project directories. The timer includes process startup and capturing the
two output streams. It excludes fixture preparation. Two unmeasured
launches precede 31 samples per command. Use `--compare /path/to/other/mod`
for alternating same-version builds. Every stdout and stderr must match
the corresponding reference launch byte for byte.

[Linux x86-64 job 161548294932](https://github.com/mkusaka/modpkg/actions/runs/52240395334/job/161548294932)
on a188659f measured a 23,913,128-byte binary. Median and 95th percentile
wall times follow. These numbers describe a shared CI runner with warm
filesystem pages. They do not measure a cold system boot.

| Command | Median ms | p95 ms |
| --- | ---: | ---: |
| `--version` | 1.116 | 1.169 |
| `--help` | 1.130 | 1.182 |
| `help install` | 1.393 | 1.595 |
| `install --offline --ignore-scripts --json` | 1.864 | 2.043 |

### Lifecycle numbers and search paths

```sh
cargo build --locked -p modpkg-run-script --example lifecycle-env
node tools/lifecycle-env.cjs target/debug/examples/lifecycle-env "$ORACLE"
node tools/lifecycle-env.cjs target/debug/examples/lifecycle-env "$ORACLE" --full
```

On Linux, set `ORACLE` to the installed npm 12.2.3 `bin/npm-cli.js`.
The native probe constructs a command without executing scripts. It
exports only the fixture's `npm_package_config_*` and PATH variables.
The comparison loads npm's bundled `@npmcli/run-script` helpers. It
removes the reference node-gyp shim entry because the direct Rust
`make_spawn_args` API has no runtime shim. All other entries, including
project and ancestor bin directories, must match exactly.

The CI subset checks 18 numeric tokens and six PATH combinations.
Both parsers receive the original JSON decimal tokens so rounding cannot
be hidden by an intervening JavaScript serialization. Cases cover
subnormal values, large integers, equal-length decimal alternatives,
exponent thresholds and signed zero. The full run adds quarter fractions
and finite binary64 values from a deterministic sequence seeded at 913441.
It exercises literal path entries, quotes, duplicate and empty components,
Unicode and trailing slashes in the supplied key order `PATH`, `Path`,
`path`. It does not test arbitrary key insertion order, inherited
mixed-case host variables or Windows command execution.

The local Linux full run matched 40,001 numeric values and 1,638 PATH
combinations. Reverting number formatting reproduced a mismatch for
`-91179136796924.62`. Restoring the old PATH merge separately reproduced
the host path leak for an explicitly empty `PATH`.

### Installed launcher overhead

[Linux job 161735553675 on 9987f27f](https://github.com/mkusaka/modpkg/actions/runs/52297407822/job/161735553675)
packed the CLI and its host-specific binary, then installed both offline
with npm 12.2.3 and scripts disabled. The probe checked native package
resolution, the installed `.bin/mod` symlink and the binary's exact bytes
against the release build. It used Node 24.24.0, Rust 1.100.1 and an
AMD EPYC 9V45 host with four visible CPUs.

Run `python3 tools/bench-startup.py "$native" --installed-launcher "$shim"`
with the installed platform executable and its `node_modules/.bin/mod`
symlink. The [workflow](../.github/workflows/materialization.yml) includes
offline packaging and entry-point checks. Two warmups for each target
precede 31 alternating pairs per command. Each launch starts with a fresh
home and project. Output streams must match byte for byte. Manual-page
lookup is excluded to avoid launching an external viewer.

| Command | Native median / p95 ms | Launcher median / p95 ms | Median paired overhead ms |
| --- | ---: | ---: | ---: |
| `--version` | 1.336 / 1.485 | 27.694 / 30.147 | 26.423 |
| `--help` | 1.383 / 1.510 | 27.398 / 30.963 | 25.983 |
| Empty offline install | 2.345 / 2.525 | 28.927 / 31.472 | 26.631 |

The launcher took longer in all 93 pairs. The difference includes Node
startup, host selection, native package resolution and process creation.
This trial does not separate their individual costs. Use the launcher
column for the user-facing installed command on this host.

#### Linux host detection

[Job 161743447762 on 9f82c7c3](https://github.com/mkusaka/modpkg/actions/runs/52299761460/job/161743447762)
ran Node 24.24.0 and a Rust 1.100.1 release on a four-CPU AMD EPYC 7763
runner. Without instrumentation, installed `--version` took a median
36.284 ms and its native executable took 1.567 ms.

The [component probe](bench-launcher.cjs) preloaded timing hooks into
fresh Node processes running the installed `--version` entry point.
It compared the default report with Node's `--report-exclude-network`
and `--report-exclude-env` options together. Every trial checked the exact
binary path, output and presence or absence of both report sections.
Only durations and presence flags were recorded. Each setup used two
warmups and 31 alternating pairs. The second setup added 128 synthetic
environment variables with 128-byte values. Each cell gives medians in
milliseconds for the default / reduced report.

| Added variables | getReport | Native spawn and execution | Total with preload | Pairs with lower total |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 1.746 / 1.596 | 3.079 / 3.142 | 36.420 / 36.630 | 15 of 31 |
| 128 | 1.840 / 1.598 | 3.275 / 3.279 | 38.974 / 38.698 | 14 of 31 |

Report generation improved in all 62 pairs. The median within-pair
changes in total time were +0.205 and +0.330 ms, respectively. These
differ from subtracting the separate medians above. Total time also
includes Node startup, module loading, instrumentation and exit. Keep
the existing libc check and leave runtime report settings untouched.

## PERF-017 allocator

The allocator command needs a glibc executable and system jemalloc in one
of the Linux x86_64 or aarch64 locations reported by `doctor`. It checks
loader mappings before starting. Both runs use the same dynamic loader.
Only the candidate uses its per-executable `--preload` option.

To isolate the offline allocator comparison, pass a directory containing
the pinned package files and the seeded `cache/_cacache` for the project.

```sh
python3 tools/optimization-bench.py allocator-project "$work/base" "$oracle" \
  typicode/lowdb "$projects/typicode/lowdb" --runs 6
python3 tools/optimization-bench.py allocator-project "$work/base" "$oracle" \
  actions/checkout "$projects/actions/checkout" --runs 6
```

Each project uses a fixed npm reference, one warm-up and an even number
of measured pairs. In the replay report, `baseline` is system malloc
and `mod` is jemalloc. The SHA-256 in the first record identifies the
single native binary. The two runner hashes in the project report identify
its temporary loader wrappers. Each trial checks the full npm tree,
the hidden lock and the original package and public lock bytes. Both
clients use the same dynamic loader and separate copies of the seed cache.

[Release job 161549334596](https://github.com/mkusaka/modpkg/actions/runs/52240725542/job/161549334596)
on 0276600b compared the same Linux x86-64 binary with system malloc and
jemalloc using five trials per condition. Each entry gives the median
wall time and the median of individual peak RSS samples. All installations
matched npm 12.2.3, including the hidden lock. The release measurements
also favor keeping the default allocator.

| Packages | Cache | System ms | jemalloc ms | System KiB | jemalloc KiB |
| ---: | --- | ---: | ---: | ---: | ---: |
| 12 | Cold | 11.74 | 13.71 | 15,260 | 20,264 |
| 12 | Offline | 5.94 | 7.57 | 13,728 | 16,948 |
| 48 | Cold | 32.02 | 34.82 | 16,520 | 21,288 |
| 48 | Offline | 12.66 | 14.17 | 14,048 | 17,224 |

### Paired offline release replays

[Release job 161854813737](https://github.com/mkusaka/modpkg/actions/runs/52332474012/job/161854813737)
on c8b98a1c measured six alternating pairs per project on Linux x86-64.
Every installation matched npm 12.2.3, including the hidden lockfile.
Both allocators used the same binary with SHA-256
`365cc91b135ee8faecacf500eaa6ccd051fab2c26166e271901007640c446ded`.

| Project | Entries | System ms | jemalloc ms | System KiB | jemalloc KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| typicode/lowdb | 819 | 237.60 | 238.34 | 18,332 | 22,364 |
| actions/checkout | 16,734 | 614.62 | 583.40 | 30,798 | 34,628 |

The table reports independent medians. The median paired differences
(jemalloc minus system) were +2.60 ms and +3,996 KiB on lowdb and
−26.26 ms and +3,752 KiB on checkout. jemalloc was faster on all six
checkout pairs and two lowdb pairs. The higher peak RSS on all twelve
pairs and the mixed timing results favor retaining the system allocator.

### Offline allocator replay on lowdb

A local x86-64 Linux run with the Ohm 1.100.0-dev debug build compared
the same executable across six alternating pairs on
`typicode/lowdb` at `6a6a4398d6c9ee72459491d89c81b818fc26e949`.
All installations matched the 819-entry npm 12.2.3 reference,
including both lockfiles. The executable SHA-256 was
`063382ccd25ba0beb6062a07758da2c6b54f82d510bfaf58996d3c6ef395c27b`.
The system jemalloc SHA-256 was
`51952ffe97354b56197c9b765582023d435cfbe1930b0c03b778bdb5faa1fff5`.

| Allocator | Median wall time (ms) | Median CPU time (ms) | Median peak RSS (KiB) |
| --- | ---: | ---: | ---: |
| System | 9,168.29 | 6,573.97 | 30,508 |
| jemalloc | 8,447.08 | 7,722.01 | 33,194 |

The median paired jemalloc minus system difference was
-148.43 ms elapsed, -331.05 ms of combined user and system CPU time,
and +2,630 KiB of peak RSS.
jemalloc ran faster on three of six pairs and used more peak memory
on all six. Other builds and tests shared this host. Retain the system allocator
pending release measurements on additional hosts.

### Earlier development profile

A shared x86_64 Linux runner used Ohm 1.100.0-dev (LLVM 23.1.5) in the
unoptimized dev profile. The source was based on `fcedda2` with the
scheduler, inventory, lock parsing, manifest cache and CLI startup edits
under evaluation. The binary SHA-256 was
`4e9252a22dbd87a6c34270c016cb56aa08bce5825fddbb97abbbfca09f8a9449`.
The system jemalloc SHA-256 was
`51952ffe97354b56197c9b765582023d435cfbe1930b0c03b778bdb5faa1fff5`.

Medians of three trials with 48 unique archives, four extra 4096-byte
files per archive and no simulated delay follow.

| Cache | Allocator | Wall time (ms) | Peak RSS (KiB) | Requests |
| --- | --- | ---: | ---: | ---: |
| Cold | System | 367.1 | 25,572 | 48 |
| Cold | jemalloc | 554.7 | 31,492 | 48 |
| Warm | System | 170.2 | 18,576 | 0 |
| Warm | jemalloc | 169.3 | 20,332 | 0 |

The warm timing difference was small and peak memory increased for both
workloads. Keep the default. The release results above cover two project sizes.
A production switch would need controlled host load and more repetitions.

## PERF-018 profile-guided optimization

[Release job 161549334596](https://github.com/mkusaka/modpkg/actions/runs/52240725542/job/161549334596)
on 0276600b used Rust 1.100.1 and LLVM 23.1.5. Two raw profiles from
the loopback training workload covered the target crates. The resulting
binary measured 23,091,896 bytes against 23,823,216 bytes for the
unmodified release. Five trials on the independent two-registry fixture
gave the following medians. The binary sizes and median peak RSS values
fell, but the startup results were mixed. The median `--version` time
moved from 1.267 to 1.269 ms and the empty offline install from 2.090
to 2.046 ms.

| Cache | Base ms | PGO ms | Base KiB | PGO KiB |
| --- | ---: | ---: | ---: | ---: |
| Cold | 47.13 | 44.04 | 16,704 | 12,548 |
| Offline | 28.04 | 26.15 | 14,600 | 12,572 |

[Separate training and evaluation job 161554008285](https://github.com/mkusaka/modpkg/actions/runs/52242196611/job/161554008285)
on 4ca33bdd added the 819-entry pinned lowdb project to the unscoped
training set. The held-out checkout tree matched npm in all 16,734
entries for both binaries, including the hidden lock. The release
binary shrank from 23,916,008 to 22,974,952 bytes.

| Evaluation workload | Base ms | PGO ms | Base KiB | PGO KiB |
| --- | ---: | ---: | ---: | ---: |
| Scoped fixture, cold | 31.08 | 29.98 | 16,636 | 12,576 |
| Scoped fixture, offline | 17.44 | 16.84 | 14,352 | 12,512 |
| actions/checkout, offline | 413.62 | 392.04 | 30,432 | 26,232 |

Each value is the median of five samples. On checkout the npm control
medians were 1,748.89 and 1,750.68 ms. Each native binary alternated with
npm in its own block. The native builds did not alternate with each
other on that project. These results justify further trials on other
projects and architectures before enabling PGO by default.

[Paired Linux evaluation on eefc6bbf](https://github.com/mkusaka/modpkg/actions/runs/52287570623/job/161702794542)
used Rust 1.100.1 and LLVM 23.1.5. Only lowdb and the synthetic unscoped
fixture trained PGO. The binary shrank from 25,374,992 to 24,425,880 bytes.

| Evaluation workload | Trials | Base ms | PGO ms | Base KiB | PGO KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Scoped fixture, cold | 5 | 37.81 | 35.83 | 17,252 | 12,512 |
| Scoped fixture, offline | 5 | 23.24 | 21.67 | 14,712 | 12,572 |
| actions/checkout, offline | 6 | 491.97 | 478.73 | 30,520 | 26,692 |

These columns show separate medians. Every checkout matched all 16,734
entries of the npm 12.2.3 reference, including the hidden lockfile.
The paired checkout elapsed differences were −14.04, −15.66, −11.20,
+24.36, −13.58 and −12.55 ms in order. Their median was −13.07 ms.
Peak RSS was lower on every pair, with a median difference of −3,862 KiB.
The outlying slower pair and single host limit the conclusion to this run.

[A second Linux release evaluation on c8b98a1c](https://github.com/mkusaka/modpkg/actions/runs/52332474012/job/161854813737)
again held checkout out of training. All six offline pairs matched the
16,734-entry npm 12.2.3 tree, including the hidden lockfile. The binary
shrank from 25,706,176 to 24,750,208 bytes. This comparison timed its
own control separately from the allocator trials above.

| Evaluation workload | Trials | Base ms | PGO ms | Base KiB | PGO KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| actions/checkout, offline | 6 | 588.04 | 568.59 | 31,250 | 26,518 |

PGO reduced elapsed time and peak RSS on every pair. The median paired
differences were −19.37 ms and −4,672 KiB. Both release evaluations
used the same held-out project on Linux x86-64. Keep PGO optional until
other projects and target architectures have comparable measurements.

### Earlier development profile

Instrument the CLI crate alone for a quick runtime check. Dependencies
remain unchanged. Use a fresh directory for every training run.

```sh
cargo rustc --locked --offline -p modpkg-cli --bin mod -- \
    -Cprofile-generate="$work/profile-build"
cp "$work/target/debug/mod" "$work/train"
python3 tools/optimization-bench.py train "$work/train" "$oracle" "$work/raw" \
    --count 16 --unique 8
```

The training run produced two nonempty raw profiles from eight cold
requests and zero warm requests. The script rejects existing profile
directories and missing profiles. Only the training executable receives
`LLVM_PROFILE_FILE`. Set `profdata` to the matching `llvm-profdata` from llvm-tools-preview.
The Linux run used LLVM 23.1.8 for both generation and merging.

```sh
"$profdata" merge -o "$work/train.profdata" "$work/raw/"*.profraw
cargo rustc --locked --offline -p modpkg-cli --bin mod -- \
    -Cprofile-use="$work/train.profdata"
cp "$work/target/debug/mod" "$work/pgo"
python3 tools/optimization-bench.py compare "$work/base" "$oracle" "$work/pgo" \
    --count 96 --unique 96 --extra-files 8 --file-bytes 16384 --runs 9
```

This comparison changes the payloads and tree size within the same
synthetic family. The later release job above used distinct real inputs
and instrumented target dependencies. A CLI-only dev build measured 40,724,792 bytes against
40,751,752 for the control. Nine runs passed the parity checks, with
median cold/warm wall times of 1,800/3,270 ms against 2,743/2,346 ms
on a busy shared machine. The opposing changes preclude a speed claim.

## PERF-019 BOLT

The standalone Linux BOLT release comparison uses an Ubuntu 24.04
disposable runner. It requires the distribution's BOLT optimizer,
merge-fdata tool and instrumentation runtime from one LLVM package.
It fails if the tools, ELF sections, cold or offline profiles, merged
data or rewritten binary are missing. No executable is published.

```sh
python3 tools/release-bolt.py /usr/lib/llvm-20 "$oracle" --seed-projects
```

With `--seed-projects`, the runner seeds the same pinned projects as PGO,
checks lowdb with the regular binary and then compares both native
executables against npm on the held-out checkout. Project replay runs
offline. Only the synthetic training fixture contributes BOLT profiles.
Omit this flag for a synthetic-only run.

The two release builds share dependencies. Only the second CLI link
retains relocation records. A five-package comparison checks that input
against the regular binary and npm before instrumentation. The driver
trains on 16 unscoped package names and then compares the rewritten
binary with the unmodified release using the held-out 48-package scoped
fixture and the fresh-process startup benchmark.

[Linux x86-64 job 161554762793](https://github.com/mkusaka/modpkg/actions/runs/52242432138/job/161554762793)
on 4df337d2 used Ubuntu BOLT 20.1.2. The stock release measured
23,933,296 bytes. Keeping relocations grew the input to 41,912,424
bytes. Two profiles merged to 5,114,694 bytes and produced a
31,238,896-byte executable. The optimizer warned that it could not
patch some assembly functions and left them unoptimized.

Five trials of the independent 48-name fixture matched npm. Cold and
offline medians moved from 34.64 and 17.72 ms to 34.83 and 17.12 ms.
Median peak RSS fell from 16,804 and 14,404 KiB to 14,444 and 12,112 KiB.
Across 31 paired launches the median version time moved from 0.927 to
0.877 ms and empty offline install from 1.540 to 1.479 ms. The mixed
install results, 30.5% larger binary and architecture-specific tooling
favor keeping the unmodified release.

[Held-out replay on 13ee86b0](https://github.com/mkusaka/modpkg/actions/runs/52288968690/job/161707478372)
used Ubuntu 24.04 and BOLT 20.1.2. The regular build was 25,316,296
bytes. The relocation input was 43,776,288 bytes. Two synthetic training
profiles merged into 5,134,675 bytes. The rewritten binary was 31,639,856
bytes, 25.0% larger than the regular release.

| Evaluation workload | Trials | Base ms | BOLT ms | Base KiB | BOLT KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Scoped fixture, cold | 5 | 51.34 | 53.40 | 17,240 | 15,832 |
| Scoped fixture, offline | 5 | 27.93 | 26.91 | 14,660 | 14,016 |
| actions/checkout, offline | 6 | 591.04 | 584.75 | 30,776 | 33,374 |

The columns show separate medians. The six alternating checkout pairs
all matched the same 16,734-entry npm tree, including both locks.
Pairwise differences in elapsed time were −13.58, −16.22, −16.16,
+4.62, −0.96 and −10.74 ms. The median was −12.16 ms. The median
paired RSS difference was +2,628 KiB. Keep the ordinary binary given
the growth in size, higher peak RSS on checkout and slower cold installs.
The PGO and BOLT comparisons used different hosts and revisions.

### Earlier development profile

Prepare and validate an ELF input on Linux using a linker that supports
retained relocation records.

```sh
cargo rustc --locked --offline -p modpkg-cli --bin mod -- \
    -C link-arg=-Wl,--emit-relocs
cp "$work/target/debug/mod" "$work/relocs"
readelf -SW "$work/relocs" | grep -E '\.rela?\.text |\.symtab '
wc -c "$work/base" "$work/relocs"
python3 tools/optimization-bench.py compare "$work/base" "$oracle" "$work/relocs" \
    --count 5 --unique 2 --runs 1
```

The dev binary grew from 40,751,752 to 51,588,136 bytes and contained
`.rela.text` and `.symtab`. Both binaries passed the five-package parity
check. Use an isolated writable workspace and the matching BOLT
runtime library for instrumentation. No performance counters are required.

```sh
mkdir "$work/bolt-raw"
llvm-bolt "$work/relocs" -o "$work/instrumented" -instrument \
    --instrumentation-file="$work/bolt-raw/cli.fdata" --instrumentation-file-append-pid
python3 tools/bench.py "$work/instrumented" "$oracle" --count 16 --unique 8 --runs 1
merge-fdata "$work"/bolt-raw/*.fdata >"$work/merged.fdata"
llvm-bolt "$work/relocs" -data="$work/merged.fdata" -o "$work/rewritten" \
    -reorder-blocks=ext-tsp -reorder-functions=hfsort+
python3 tools/optimization-bench.py compare "$work/base" "$oracle" "$work/rewritten" \
    --count 12 --unique 6 --runs 3
```

On x86_64 Linux, BOLT 19.1.7 produced two training files. The rewritten
binary measured 48,983,664 bytes. Three parity runs passed, with median
cold/warm wall times of 131/148 ms against 213/85 ms. This was a separate
workload from PGO. BOLT reported relocation warnings and skipped some
assembly functions. The Linux release experiment above extends this result.
The later held-out checkout run covers one real project. Portability
remains open. Keep the rewritten executable out of release artifacts.

## PERF-020 HTTP/3 negotiation

The HTTP transport comparison workflow runs on changes to the probe,
its tests or that workflow. It uses a digest-pinned Node 24 container
with Debian trixie packages and requires ten transfers for each protocol.
A skipped negotiation fails this dedicated job. The Rust registry client
is not involved in this measurement.

Run the optional transport probe with Node 24, curl 8.1+ with HTTP/3,
OpenSSL 3 and Caddy 2.6.2 or newer on PATH. The tests require only Node.

```sh
node --test tools/test-http3-bench.cjs
node tools/http3-bench.cjs 10
```

The probe creates a temporary localhost certificate and Caddy configuration.
The server binds one IPv4 loopback port for TCP and UDP, plus a second
loopback port serving only HTTPS over TCP. Automatic
HTTPS provisioning and the admin API are disabled. curl ignores user
configuration and proxies, resolves localhost explicitly and verifies the
temporary certificate. No system trust changes or downloads are needed.

The control uses HTTP/2 if curl supports it, otherwise HTTP/1.1. The
candidate uses `--http3-only`. The server accepts requests for one
deterministic 256-version registry document with `Cache-Control: no-store`
and returns the same cache directive. One unmeasured transfer per protocol
warms the server. Each trial uses fresh curl processes in alternating order.
The probe checks the actual HTTP version, connection count, TLS verification,
status, cache headers, size and complete response bytes before reporting
timings. Any unexpected fallback or failed validation invalidates the run.

On the TCP-only port the same probe alternates direct HTTPS with
`--http3`. A fresh local UDP socket receives and drops the attempted
QUIC datagrams. Each fallback must include a UDP probe and complete
with the same verified TLS, HTTP version and payload as its TCP control.
The two fallback medians are separate from successful HTTP/3 negotiation.

A successful JSON report lists the tool versions, payload hash, per-transfer
cumulative curl times in milliseconds through TLS, first byte and completion,
and median total times. These exclude process startup. Missing tools or
missing curl HTTP/3 support produce a JSON `skipped` result.

[Run 52178662390](https://github.com/mkusaka/modpkg/actions/runs/52178662390)
on dda345b completed ten measured pairs with Node 24.24.0, curl 8.14.1
and Caddy 2.6.2. The 38,646-byte response matched for every transfer.
Median total time was 4.29 ms for HTTP/2 and 5.43 ms for HTTP/3. There
was no benefit on this loopback workload to justify changing the default.
The registry client uses ureq and has no HTTP/3 transport. This experiment cannot establish
install speed, pooled-connection performance or native fallback behavior.

[Job 161550652222](https://github.com/mkusaka/modpkg/actions/runs/52241138229/job/161550652222)
verified 40 measured responses with curl 8.14.1 and Caddy 2.6.2.
Ten alternating pairs measured median transfer times of 3.91 ms for
HTTP/2 and 4.95 ms for HTTP/3. On the separate TCP-only listener the
medians were 4.27 ms for direct HTTP/2 and 53.79 ms after a confirmed
UDP probe followed by HTTP/2 fallback. Timing includes the wait for
the unresponsive UDP endpoint. These curl results provide no reason to
change the native registry transport.

The registry client uses ureq 3.6.0 with ureq-proto 0.7.3 and HTTP/1.1.
The production lockfile includes Quinn through another client, but no HTTP/3
framing implementation. The [reqwest 0.13.5 feature list](https://github.com/seanmonstar/reqwest/blob/v0.13.5/Cargo.toml)
requires the optional h3 and h3-quinn crates and the
[unstable build flag](https://github.com/seanmonstar/reqwest/blob/v0.13.5/src/lib.rs).
Enabling those dependencies would still leave the registry client's
request policy, TLS trust settings, pool partitioning and timeout handling
to implement and test. Revisit this choice if a native comparison on
representative links demonstrates a benefit, including on TCP-only hosts.
Keep registry writes out of negotiation experiments to avoid replaying
side effects.

### Native loopback transport comparison

The independent Cargo workspace in `tools/http3-native` runs the existing
`modpkg-npm-registry-fetch` client against a Rust HTTP/3 client built
with Quinn, h3 and h3-quinn. Its own lockfile leaves the application
workspace and runtime unchanged. The **Native HTTP transport comparison**
workflow runs on changes to this experiment and on manual dispatch.
To repeat on Linux with stable
Rust, Node 24, Caddy 2.6.2 and OpenSSL 3 on PATH, run the following.

```sh
cd tools/http3-native
cargo +stable fmt --check
cargo +stable clippy --locked --all-targets -- -D warnings
node --test test.cjs
cargo +stable build --release --locked
node run.cjs target/release/modpkg-http3-native 10
```

Both clients use rustls with AWS-LC, a private temporary CA and an
anonymous GET on the same IPv4 loopback fixture. Each must reject an
untrusted CA. The fixture permits only GET on `/fixture` and responds
with `Cache-Control: no-store`. Both clients compare all 38,646 bytes.
The harness checks request count, method, protocol, client ports, status,
size and absence of credential headers in Caddy's access log. One warm-up
per protocol establishes the pooled sessions. Fresh sessions must use a
different client port from the warm-up. The two measurements in each
pair alternate order across trials.

The TCP-only listener has a matching UDP sink. Each candidate must time
out during QUIC negotiation and the sink must receive a datagram from
that client's endpoint before the ordinary registry GET can start.
The 75 ms probe budget is a benchmark parameter. No HTTP request is
replayed. This deliberately measures the cost of a serial probe, which
differs from a transport race or a cached protocol preference.

The following local **debug** run used Rust 1.101.0, Node 24.24.0,
Caddy 2.6.2 and OpenSSL 3.5.10 on Linux. It used `cargo +stable build
--locked` and `target/debug/modpkg-http3-native` with debug symbols
disabled. Medians cover ten trials per cell in one process, timed from
the client call through payload verification. Configuration loading and
server setup are outside the timed region.

| Condition | Registry HTTP/1.1 (ms) | HTTP/3 or UDP probe then HTTP/1.1 (ms) |
| --- | ---: | ---: |
| Fresh | 22.385 | 17.777 |
| Pooled | 3.194 | 3.821 |
| TCP only | 23.543 | 108.633 |

Fresh HTTP/3 completed sooner here. Pooled HTTP/3 took longer and
the unavailable UDP path incurred a substantial delay. This shared-host
debug run does not establish a release build, installation or WAN
speedup. Keep the current registry transport. The H3 experiment has no
credential, proxy, redirect, retry, conditional cache, archive or write
support and must stay outside production request handling.

The [Linux release run at c8b98a1c](https://github.com/mkusaka/modpkg/actions/runs/52332474043/job/161854813717)
used the same 38,646-byte fixture and ten alternating pairs per condition.
The current client was faster in all three cases. The fresh connection
result reversed the local debug ordering. Neither environment sampled
internet traffic.

| Condition | Registry HTTP/1.1 (ms) | HTTP/3 or UDP probe then HTTP/1.1 (ms) |
| --- | ---: | ---: |
| Fresh | 3.277 | 4.553 |
| Pooled | 0.533 | 0.916 |
| TCP only | 2.844 | 80.309 |

## PERF-021 platform I/O

On Linux, the allocator trials above recorded median child resource
counters of 0 block inputs and 3,488 block outputs cold, then 0 and 2,328
warm for both allocators. These counts reflect OS accounting and page
cache effects. They cannot establish the number of filesystem calls.
The resource helper uses POSIX getrusage on Linux and macOS. On Windows
it samples the CPython child process handle after exit for peak working set,
user and kernel times and I/O counts. The Windows operation and byte counters
include non-file handles. Do not equate them with POSIX block counts.

Run the native-only smoke comparison on each platform with
`python3 tools/bench.py target/debug/mod --compare-serial --resources --count 12 --unique 3 --runs 2 --extra-files 4`
(use `mod.exe` on Windows). It compares the complete trees across serial and
default runs, checks request counts and reports counters per process. Supply
the npm CLI path after the binary for the independent oracle comparison.
For the corresponding release measurements, see the three-platform release profile below.

After collecting results, unset `CARGO_TARGET_DIR` to restore the usual
build location if you started with the default.

### Linux snapshot streaming (PERF-021)

When Linux cannot clone a cache entry larger than 4 MiB, the verified
snapshot writer now uses a 64 KiB heap buffer. It still hashes the bytes
in the same pass and verifies size and integrity before any extraction.
Network readers keep the 8 KiB default. A successful reflink bypasses
this buffer.

```sh
cargo test --locked -p modpkg-ssri --test integrity_stream
cargo test --locked -p modpkg-cacache --lib verified::tests
cargo run --release --locked -p modpkg-cacache --example snapshot-io
```

The release example forces streaming on private files, even where the
filesystem supports cloning. It alternates the copy order across eight
pairs of 4,198,400-byte transfers, verifies SHA-512 and compares all
output bytes. The timer includes copying and digest verification.
On Linux it reads `/proc/thread-self/io` and subtracts the calls needed
to read the counters themselves. Missing counters produce empty lists.

| Buffer | Read calls including EOF | Write calls | Median ms |
| --- | ---: | ---: | ---: |
| 8 KiB | 514 | 513 | 15.453 |
| 64 KiB | 66 | 65 | 12.575 |

The counts held across every pair in an isolated release build of the
two crates on x86-64 Linux, ext4 and stable Rust 1.101.0. This is 896
fewer read and write calls per copy at the cost of a temporary 64 KiB
allocation per active fallback. The shared-host elapsed times cover the
copy operation only. They do not predict whole installation performance.

[Release job 161864207402](https://github.com/mkusaka/modpkg/actions/runs/52335225163/job/161864207402)
on fa8eccfb reproduced the exact call counts in all eight pairs on
Linux x86-64, AMD EPYC 9V74, four visible CPUs and Rust 1.100.1.
The 8 KiB and 64 KiB median times were 9.206 and 7.923 ms respectively.
The separate cache read test streamed seven of seven snapshots on ext4
(median 8.049 ms) and cloned seven of seven on reflink-enabled XFS
(median 7.948 ms). Each snapshot retained its original bytes after
in-place mutation of the cache entry, and verification rejected the
corrupted source on the final read.

### Large file snapshots on macOS and Windows

macOS and Windows use the same bounded 64 KiB copy path as Linux for
verified disk snapshots larger than 4 MiB. Each active copy allocates
one temporary buffer. Smaller entries, network streams and other targets
retain their existing behavior. A copy is private until the final size
and integrity checks pass.

The release I/O workflow now runs the snapshot example, cache mutation
tests and a cold/offline npm comparison with a 12 MiB payload on all
three hosts. The example counts `File` read and write calls on every host
and checks that the larger buffer reduces both counts over eight pairs.
Only Linux reports the separate kernel counters. File calls do not
measure physical device traffic or guarantee a latency improvement.

On a shared x86-64 Linux host, all eight Ohm debug pairs produced
matching file and kernel counters. The 4,198,400-byte payload went from
514 reads and 513 writes to 66 reads and 65 writes. Median times were
684.3 ms and 689.7 ms respectively, so this run demonstrates fewer calls
only.

At c23b68e9 the Rust 1.100.1 release jobs repeated the 4,198,400-byte
snapshot comparison on three native runners. In all eight pairs on each
runner, switching from 8 KiB to 64 KiB reduced file reads from 514 to 66
and writes from 513 to 65. Linux kernel counters agreed with those counts.
The isolation and streaming integrity tests passed on each host.

| Runner | Logical CPUs | 8 KiB median ms | 64 KiB median ms |
| --- | ---: | ---: | ---: |
| [Linux x86-64](https://github.com/mkusaka/modpkg/actions/runs/52355831210/job/161934935445) | 4 | 10.767 | 9.294 |
| [macOS arm64](https://github.com/mkusaka/modpkg/actions/runs/52355831210/job/161934935365) | 3 | 17.495 | 15.745 |
| [Windows x86-64](https://github.com/mkusaka/modpkg/actions/runs/52355831210/job/161934934889) | 4 | 7.859 | 6.322 |

The same jobs separately installed one package containing a 12 MiB file
in a 7,166,842-byte archive. Each CLI made one request on each cold run
and none offline. The table gives medians across three runs per condition.
Peak memory covers the install process. These end-to-end times include
startup and extraction and cannot isolate the effect of the copy buffer.

| Runner | npm cold / offline ms | mod cold / offline ms | mod peak KiB cold / offline |
| --- | ---: | ---: | ---: |
| Linux | 485.37 / 415.48 | 105.21 / 97.44 | 13,672 / 13,052 |
| macOS | 406.03 / 386.71 | 127.66 / 105.24 | 8,208 / 7,280 |
| Windows | 373.87 / 333.45 | 99.75 / 83.80 | 8,872 / 7,820 |

### Cross-platform smoke measurements

The debug comparison above ran twice per condition with three archive
requests on every cold trial and none offline. Each process started with an
empty installation directory. The public lock and complete installation
snapshot matched between the default and serial runs, including hidden locks.
The manual release benchmark now runs on all three platforms and adds npm
as an independent reference.

| Runner and commit | Default cold / warm (ms) | Serial cold / warm (ms) | Default peak KiB cold / warm | Default I/O cold / warm |
| --- | ---: | ---: | ---: | --- |
| [Linux ca06ee5](https://github.com/mkusaka/modpkg/actions/runs/52160176533/job/161291020539) | 17.99 / 14.71 | 35.04 / 29.07 | 25,164 / 24,720 | 808 / 728 output blocks |
| [macOS 737315d](https://github.com/mkusaka/modpkg/actions/runs/52160418614/job/161291793857) | 65.86 / 24.55 | 38.56 / 30.25 | 15,088 / 13,664 | 0 / 0 output blocks |
| [Windows ed9877b](https://github.com/mkusaka/modpkg/actions/runs/52159820662/job/161289901807) | 63.47 / 45.46 | 84.06 / 70.97 | 14,940 / 13,008 | 279,841 / 249,894 write bytes |

Times are medians of two runs, memory is the larger peak and I/O counts
were identical within each pair. Treat these as instrumentation checks.
The two macOS default cold times were 106.80 and 24.92 ms. A zero block
count does not imply that no files were written. The three jobs used
different commits and later failed unrelated Nextest cases. They provide
no basis for ranking operating systems or claiming a release speedup.
POSIX data before ca06ee5 used timed process polling with exponential
backoff and should be remeasured before comparing short commands.

### Linux pathname operations

Run `python3 tools/bench-syscalls.py target/release/mod --count 12 --unique 3 --runs 2 --extra-files 4`
on Linux with strace and permission to trace the child process. The wrapper
counts pathname operations for each serial and default install, including
failed file lookups and startup. It does not count descriptor-only reads
and writes. Compare time separately with the uninstrumented benchmark.
The standalone parser tests run with `python3 tools/test-bench-syscalls.py`.

### Optional release profiles (PERF-021)

Use **Actions → Release I/O profiles → Run workflow** to measure one
hosted runner (Ubuntu by default), or select `all` for the three OSes.
Updates on main to this workflow, its two profiling scripts or semver
examples run all three platforms with three repeats and request Linux tracing. Choose three or seven runs per condition.
Enable tracing for an additional Linux pass when strace is available.

For a local run after `cargo build --locked --release --bin mod`:

```sh
python3 tools/bench-release.py target/release/mod --runs 3 --trace > profile.jsonl
```

Use `mod.exe` on Windows. The untraced pass uses the same 12-package,
three-archive fixture as the debug smoke job. Each runner's step log and
job summary contain six JSON lines for npm, default and serial operation with
cold and offline caches. The optional trace adds four lines. Copy the
JSONL block from the summary to retain raw samples. Each line includes
the binary digest, OS, architecture, run identity, tracing status and
original measurement. A skipped trace supplies a reason, never a zero
count. Compare untraced timings on the same runner type and workload.
The local command above measures native installs only. Hosted comparisons
also pass the pinned npm CLI to the wrapper.

### Comparing release binaries and the npm oracle

Save a release binary from the baseline checkout before building the
candidate with the same Rust toolchain, target and Cargo options. Supply
any of the local comparison tools to the reporting wrapper:

```sh
python3 tools/bench-release.py target/release/mod \
  --baseline /path/to/previous/mod \
  --oracle /path/to/node_modules/npm/bin/npm-cli.js \
  --bun /path/to/bun \
  --cycles 2 > comparison.jsonl
```

The wrapper checks the oracle package version (12.2.3). It does not
download a reference or build either binary. All untraced trials share
one loopback registry, rotate execution order, use private caches and
require equal installation snapshots, including the hidden lock for native and npm.
Bun may omit npm's private lock but must preserve the manifest, public lock and
all package bytes, permissions and links. Untraced rows include an installed
payload tree digest (excluding lockfiles at the project root and at the root of
`node_modules`) alongside the independent input archive corpus digest. The
unmodified input lock is checked on every trial. Results are emitted
only after all comparisons pass. Each additional reference adds cold and
offline rows. Use `--cycles 2` for two complete order rotations on a quiet
machine: every executable occupies each position exactly twice. The untraced
records contain the actual zero-based positions for each round; the report
rejects skipped, repeated or inconsistent positions. Number of rounds depends
on the number of tools; `--runs 3` remains a shorter smoke test, not necessarily
a balanced comparison. Cold request counts can differ if the reference downloads
one archive per alias. The report reconciles per-origin GET and accepted-connection
counts for every sample; offline requires zero of **both**, including when a
client opens a socket but sends no GET. Untraced comparisons must use the
same single undelayed HTTP origin and connection policy.

Group by `measurement.cli`, `measurement.warm` and `tool`. Each row's
`sha256` identifies its native executable or npm entry script as indicated
by `digest_kind`. The npm digest does not cover its entire dependency
tree. When supplied, the Bun executable digest and reported version identify the
comparison tool. The commit, when present, identifies the reporting workflow.
`--trace` adds separate native-only passes for the candidate and baseline,
including their serial modes. Both binaries must support
`--maxsockets=1` and three cold requests for the trace fixture.

## Release I/O observations

[Run 52175645108](https://github.com/mkusaka/modpkg/actions/runs/52175645108)
on bf6de14 used a loopback registry, 12 package entries and three distinct
archives. Medians in milliseconds across three runs per condition include
process startup. These small fixtures do not predict real project latency.

| Runner | Cache | npm 12.2.3 | mod serial | mod |
| --- | --- | ---: | ---: | ---: |
| Linux x64 | Cold | 232.18 | 7.94 | 5.98 |
| Linux x64 | Offline | 194.24 | 5.80 | 4.18 |
| Windows x64 | Cold | 801.19 | 52.38 | 42.62 |
| Windows x64 | Offline | 804.95 | 43.96 | 33.90 |

The Linux trace counted 658 cold and 606 offline pathname syscalls by
default, versus 634 and 598 in serial mode. Concurrent execution saved
elapsed time here despite extra filesystem work. Both native modes made
three cold requests, npm made twelve, and all offline trials made zero.

### Offline project replay

The Linux release profile fetches only the pinned package manifests and
locks for lowdb and actions/checkout from Git. A separate npm ci seeds a
dedicated cache with scripts disabled. The harness checks both input hashes,
copies the cache for each runner and performs one unmeasured pair followed
by alternating timed pairs in empty directories. Each install must match
the first npm tree, including hidden lock bytes, before timing is reported.
Setup, cache copies and tree hashing are outside the timed subprocess.

Use an immutable pathname for the native mod, optional baseline and Bun
executables. The harness records each SHA-256 before the first install,
checks file metadata around each native invocation and rechecks bytes before
returning any measurements. Replacing a binary during replay invalidates the
whole report, even if its replacement produces identical package trees.
These checks are outside the timed subprocess; they do not attest a build's
source revision or npm's interpreter and dependencies.

```sh
python3 tools/bench-project.py target/release/mod /oracle/bin/npm-cli.js \
  typicode/lowdb /checkout /seed-cache --runs 3
```

The input directory must contain the two pinned files. The cache directory
must contain the corresponding npm _cacache. Use a fresh dedicated cache.
These measurements exclude lifecycle scripts and build steps.

[Linux x64 run 52177077646](https://github.com/mkusaka/modpkg/actions/runs/52177077646)
on b2b495e matched every timed and warmup installation against npm 12.2.3.
These elapsed times cover offline ci only. Each pair starts with empty
project directories and warm tool caches. The first measured pair ran npm
first, the second ran mod first and the third ran npm first again.

| Project | Entries | npm ms (3 samples) | mod ms (3 samples) | Median npm / mod ms |
| --- | ---: | --- | --- | --- |
| typicode/lowdb | 819 | 510.24, 509.89, 513.03 | 177.46, 172.25, 169.45 | 510.24 / 172.25 |
| actions/checkout | 16734 | 1984.22, 2008.01, 2016.95 | 432.63, 423.91, 488.19 | 2008.01 / 432.63 |

The same Ubuntu 26.04 x64 runner used rustc 1.100.1. Medians below
are computed independently across the three measured subprocesses.
Block output counts are OS accounting units from getrusage, not file
counts. Smaller RSS and lower elapsed time coincided with higher output
counts on both projects. These counters cannot attribute the writes to
individual files.

| Project | CLI | Peak RSS (MiB) | User CPU (ms) | System CPU (ms) | Block outputs |
| --- | --- | ---: | ---: | ---: | ---: |
| lowdb | npm | 205.44 | 542.30 | 270.64 | 143040 |
| lowdb | mod | 16.86 | 190.05 | 82.25 | 175136 |
| checkout | npm | 455.00 | 2435.58 | 1660.87 | 325640 |
| checkout | mod | 29.11 | 328.67 | 465.40 | 335072 |

### Large verified snapshots

On Linux, the release workflow probes reflink support in the temporary
directory and replays a 12 MiB pseudorandom hex file in one tarball.
The compressed archive exceeds the 4 MiB on-disk snapshot threshold.
Run the same profile from the repository root with:

```sh
python3 tools/bench.py target/release/mod "$oracle" --resources \
  --count 1 --extra-files 1 --file-bytes 12582912 --runs 3
```

Set `oracle` to the path to npm 12.2.3's npm-cli.js. The cold and warm
trees share one reference, including the hidden lock. The probe only
establishes filesystem capability. Individual clone attempts can still
fall back to a streamed copy. Compare a previous binary with
`--baseline /path/to/previous/mod` on the same filesystem before
attributing a timing difference to cloning.

[Linux job 161353933355](https://github.com/mkusaka/modpkg/actions/runs/52179694286/job/161353933355)
at b2740b9 used streamed copies. All twelve installations matched,
including the hidden lock, with one cold request and zero warm requests
per run for a 7,166,842-byte compressed archive.

| CLI | Cache | Samples (ms) | Median (ms) | Median peak RSS (MiB) | Block outputs |
| --- | --- | --- | ---: | ---: | ---: |
| npm | Cold | 270.67, 264.36, 263.42 | 264.36 | 125.34 | 38624 |
| npm | Warm | 244.40, 238.02, 238.85 | 238.85 | 113.73 | 24608 |
| mod | Cold | 71.95, 71.35, 72.09 | 71.95 | 12.40 | 52608 |
| mod | Warm | 93.02, 84.46, 84.24 | 84.46 | 12.25 | 38600 |

Warm mod installs took longer than cold ones on this fixture and wrote
13,992 more blocks than warm npm. The elapsed times compare two complete
CLIs. They do not measure the effect of reflinks.

### Three-platform release profile

[Run 52179694286](https://github.com/mkusaka/modpkg/actions/runs/52179694286)
at b2740b9 measured a synthetic loopback install of 12 names sharing three
archives. Each package contained four additional 4 KiB files. There was no
artificial network delay. Each CLI started with a separate cache, and each
trial removed node_modules. Warm runs required offline mode. Every tree
matched the same npm reference, including hidden lock bytes. The serial
configuration sets --maxsockets=1. Cells show cold / warm medians across
three samples, with peak memory calculated separately per process.

| Host | CLI | Elapsed (ms) | Peak RSS or working set (MiB) | GETs |
| --- | --- | ---: | ---: | ---: |
| Linux x64 | npm | 219.59 / 185.68 | 103.29 / 99.71 | 12 / 0 |
| Linux x64 | mod-serial | 7.58 / 5.51 | 12.63 / 12.34 | 3 / 0 |
| Linux x64 | mod | 5.69 / 3.93 | 12.45 / 12.26 | 3 / 0 |
| macOS arm64 | npm | 427.39 / 393.40 | 107.06 / 103.38 | 12 / 0 |
| macOS arm64 | mod-serial | 37.62 / 24.39 | 7.94 / 7.00 | 3 / 0 |
| macOS arm64 | mod | 22.81 / 21.93 | 8.64 / 7.22 | 3 / 0 |
| Windows x64 | npm | 912.10 / 849.27 | 84.65 / 81.21 | 12 / 0 |
| Windows x64 | mod-serial | 69.07 / 58.18 | 8.48 / 7.46 | 3 / 0 |
| Windows x64 | mod | 54.85 / 44.92 | 8.60 / 7.64 | 3 / 0 |

The fixture favors request coalescing and includes startup time. Use these
numbers to compare modes on each host. They cannot predict registry
latency, large dependency graphs or a Bun comparison.

#### Pinned project replay on three platforms

[Run 52287570638 on eefc6bbf](https://github.com/mkusaka/modpkg/actions/runs/52287570638)
replayed pinned inputs with npm 12.2.3 and the regular release binary.
Each client started in a fresh project directory with scripts disabled.
The first mode used a seeded offline cache. The second used an empty
cache and allowed registry requests. All three measured pairs per mode
matched the offline npm reference, including both locks. Tree and
hidden lock hashes agreed between modes on every host. Each timing
cell shows the offline / empty-cache median in milliseconds.

| Platform | Project | Entries | npm ms | mod ms |
| --- | --- | ---: | ---: | ---: |
| [Linux x64](https://github.com/mkusaka/modpkg/actions/runs/52287570638/job/161702795982) | lowdb | 819 | 844.28 / 1,268.56 | 238.27 / 320.49 |
| Linux x64 | checkout | 16,734 | 3,885.88 / 5,507.21 | 587.47 / 1,627.63 |
| [macOS arm64](https://github.com/mkusaka/modpkg/actions/runs/52287570638/job/161702796147) | lowdb | 818 | 1,207.65 / 1,581.34 | 372.89 / 451.54 |
| macOS arm64 | checkout | 16,741 | 4,533.25 / 6,670.97 | 2,119.64 / 3,647.54 |
| [Windows x64](https://github.com/mkusaka/modpkg/actions/runs/52287570638/job/161702795535) | lowdb | 826 | 6,724.67 / 8,473.26 | 457.44 / 1,137.23 |
| Windows x64 | checkout | 16,818 | 94,340.72 / 106,147.95 | 7,490.15 / 9,309.75 |

Compare clients within each job. Each platform has its own installation
layout and host filesystem. Empty-cache trials include network latency.
The long Windows checkout times are observations on that runner. These
trials do not isolate the cause.

#### Windows archive buffering on b1fdda27 (PERF-021)

Compare [1e1418cd](https://github.com/mkusaka/modpkg/actions/runs/52417682309/job/162145355572)
with [b1fdda27](https://github.com/mkusaka/modpkg/actions/runs/52418924206/job/162149579729).
Both runs used npm 12.2.3 and the same pinned project revisions. All four
tree digests and both lock digests per condition matched across builds.
Each column is an independent median of three mod processes after one
warmup pair. Process write operations include non-file handles.

| Project | Cache | Writes before | Writes after | Bytes before | Bytes after | ms before | ms after |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lowdb | seeded | 10554 | 2046 | 84325658 | 84325661 | 1213.6 | 728.1 |
| lowdb | empty | 14288 | 5784 | 107768990 | 107768990 | 752.6 | 810.4 |
| checkout | seeded | 28398 | 16900 | 128461191 | 128424040 | 10120.6 | 10079.0 |
| checkout | empty | 29961 | 18468 | 153336784 | 153299633 | 12545.9 | 12451.9 |

The 64 KiB tar member buffer and cache staging changes coincided with
38–81% fewer process write operations. Byte counts changed by less than
0.04% and median peak memory by less than 1% in each condition. Empty-cache
lowdb took 7.7% longer. The hosts were separate and empty-cache installs
include network time. These results establish neither a uniform latency
improvement nor a reduction in physical disk traffic.

### Paired process I/O on ce944c19 (PERF-021)

[Release replay 52410682304](https://github.com/mkusaka/modpkg/actions/runs/52410682304)
recorded three measured pairs per condition after a warmup. All six
platform and project combinations matched their tree, public and hidden
lock digests across cache states. For each metric below, subtract npm
12.2.3 from mod within the pair, then take the median. Empty-cache
trials include network requests. Times and peak memory are rounded.

The output column uses Windows process write operations or Unix
`ru_oublock` as reported by the host. Their units differ. Windows
process counters include non-file handles. A zero on macOS cannot
establish an absence of disk writes.

| Host | Project | Cache | Time Δ ms | Peak Δ MiB | Output Δ | Windows write Δ bytes |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| [Linux](https://github.com/mkusaka/modpkg/actions/runs/52410682304/job/162121692776) | lowdb | seeded | -565 | -186 | 32096 | n/a |
| [Linux](https://github.com/mkusaka/modpkg/actions/runs/52410682304/job/162121692776) | lowdb | empty | -853 | -151 | 26544 | n/a |
| [Linux](https://github.com/mkusaka/modpkg/actions/runs/52410682304/job/162121692776) | checkout | seeded | -2761 | -425 | 9320 | n/a |
| [Linux](https://github.com/mkusaka/modpkg/actions/runs/52410682304/job/162121692776) | checkout | empty | -2808 | -339 | -1680 | n/a |
| [macOS](https://github.com/mkusaka/modpkg/actions/runs/52410682304/job/162121693067) | lowdb | seeded | -309 | -184 | 0 | n/a |
| [macOS](https://github.com/mkusaka/modpkg/actions/runs/52410682304/job/162121693067) | lowdb | empty | -524 | -152 | 0 | n/a |
| [macOS](https://github.com/mkusaka/modpkg/actions/runs/52410682304/job/162121693067) | checkout | seeded | -1148 | -454 | 0 | n/a |
| [macOS](https://github.com/mkusaka/modpkg/actions/runs/52410682304/job/162121693067) | checkout | empty | -1068 | -353 | 0 | n/a |
| [Windows](https://github.com/mkusaka/modpkg/actions/runs/52410682304/job/162121693072) | lowdb | seeded | -12058 | -164 | 6916 | 25868616 |
| [Windows](https://github.com/mkusaka/modpkg/actions/runs/52410682304/job/162121693072) | lowdb | empty | -12597 | -122 | 6737 | 24395225 |
| [Windows](https://github.com/mkusaka/modpkg/actions/runs/52410682304/job/162121693072) | checkout | seeded | -122904 | -329 | 23948 | 77095385 |
| [Windows](https://github.com/mkusaka/modpkg/actions/runs/52410682304/job/162121693072) | checkout | empty | -127859 | -289 | 19329 | 74754265 |

All 12 paired medians favored mod for elapsed time and peak memory.
All four Windows conditions had higher process write counts and bytes.
Linux reported more block outputs in three conditions. These measurements
do not attribute the extra output to a specific installation step.
`tools/bench-project.py` now includes the applicable counters in
`median_mod_minus_npm` and, when requested, `median_mod_minus_baseline`.
The table uses the raw samples retained in the original logs.

After timing, `seed_archives` matches installed lock locations to the
offline seed, verifies each distinct single SRI pin and reports compressed
bytes. Locations without a matching single pin are counted as unmatched.
`large_bytes` counts the subset strictly above cacache's 4 MiB in-memory
limit. These are candidates for private disk snapshots on a seeded read.
The same seed describes the workload for empty-cache trials. Counts do
not imply that a client read a given object or wrote it exactly once.

Project samples also record `node_modules_bytes`, the sum of regular
file sizes under node_modules, including the hidden lock and excluding
symlinks and the two root inputs. The snapshot reuses its existing stat
results after the measured process exits. On Windows,
`write_minus_module_bytes` subtracts that logical size from the reported
process write bytes. A negative result means the counter is smaller than
the completed output. It does not measure bytes saved. Process counters
also cover non-file handles, while logical sizes count each pathname and
exclude temporary and cache files. Neither measures physical disk traffic.

[Windows release replay on 5e210c03](https://github.com/mkusaka/modpkg/actions/runs/52524807938/job/162503069294)
used npm 12.2.3 and three alternating pairs per row. Both tools produced
the same tree and both lockfiles. Columns show bytes, with the median
process count for each tool.

| Project | Cache | Installed regular files | npm writes | mod writes |
| --- | --- | ---: | ---: | ---: |
| lowdb | Seeded | 68,313,629 | 58,457,044 | 84,325,661 |
| lowdb | Empty | 68,313,629 | 83,373,755 | 107,768,990 |
| checkout | Seeded | 123,808,567 | 51,365,806 | 128,424,039 |
| checkout | Empty | 123,808,567 | 78,582,485 | 153,299,632 |

npm reported fewer bytes than the installed files in three cases. The
largest shortfall was 72,442,761 bytes on seeded checkout. The higher
mod process count remains unexplained. File-level tracing would be
needed to attribute it to extraction, cache or other operations.

#### Windows archive and cache writes (PERF-021)

On [e2d1a01f](https://github.com/mkusaka/modpkg/actions/runs/52560662939/job/162626724339),
seeded Windows lowdb wrote 16,012,032 process bytes above the installed
output. Its two archives over 4 MiB totaled 16,012,004 bytes. Checkout
wrote 4,615,472 bytes above the installed output, with one such archive
of 4,377,468 bytes. These sizes suggest a source of writes without
attributing the difference from npm to physical disk traffic.

[Windows on 1bd60a93](https://github.com/mkusaka/modpkg/actions/runs/52579016996/job/162690713926)
compared a 16 MiB reservation pool against ec4ed0f1 on the same runner
using three offline pairs per project. All tree and lock digests matched
npm 12.2.3. The lowdb process wrote 16,012,004 fewer bytes but used
13,258,752 more peak RSS bytes (median paired differences). Median
elapsed time rose from 416 to 560 ms. Checkout wrote 4,377,468 fewer
bytes with median time falling from 7,820 to 7,097 ms. The direction of
the timing change varied within each set of pairs. These are process
counters, not physical disk measurements. The smaller pool below limits
the extra memory and cannot hold both large lowdb archives at once.

[The 8 MiB trial on 78ce525f](https://github.com/mkusaka/modpkg/actions/runs/52586601333/job/162716981214)
repeated the same comparison against ec4ed0f1 on a new runner. Paired
process write volume fell by 6,235,378 bytes for lowdb and 4,377,468 for
checkout. Median paired peak RSS changes were +3,538,944 and -151,552
bytes. Median elapsed times were 523 to 517 ms and 9,519 to 9,651 ms,
respectively. Checkout was slower in all three pairs. The smaller pool
limits extra memory while reducing writes on both inputs. Neither run
establishes a general speedup. In all four cache/project combinations
the process still recorded more write bytes than npm.

For Windows archive cache hits, cacache can reserve up to 8 MiB across
workers for additional private snapshots above the normal 4 MiB cutoff.
There is no wait for capacity. Excess snapshots keep the disk path.
The reservation ends when the snapshot is dropped or converted to a
caller-owned byte vector. These larger snapshots still use streaming
extraction, with size and SRI checked before the first read. Network
input and generic cache reads retain the original thresholds.
Push a branch matching `codex/windows-io-*` with a change to the measured
paths to run the Windows release profile before integration. For offline
trials only, the staging job builds main in a separate checkout, logs its
revision and alternates native execution order within each npm-validated
round. Compare `median_mod_minus_baseline` and both executable digests.
The main branch still runs all three platforms without an extra build.

The Windows extraction path buffers members over 8 KiB with a capacity
of at most 64 KiB. The final flush is fallible. The caller still compares
the actual byte count with the header and checks tar padding and the gzip
trailer. To compare the direct writer with the buffered writer on the same
131,073 bytes delivered in 4 KiB chunks, run:

```sh
cargo test --locked --release -p modpkg-pacote --lib buffered_member_combines_short_reads -- --nocapture
cargo test --locked -p modpkg-cacache --lib identical_put_skips_staging
cargo test --locked -p modpkg-cacache --lib duplicate_disk_publish_skips_staging
cargo test --locked -p modpkg-arborist --test reify_mixed_pins
```

The first test counts calls to the writer, including the final partial
chunk. It also checks short input and a failing final write. The second
runs on Windows and rejects any staging attempt for a verified, identical
bulk put. A same-length corrupt object must still be repaired. The third
uses a 4 MiB plus one byte private snapshot and fails if a duplicate
publication requests another staging file. It checks that a same-size
mutation cannot alter the private snapshot and that a later put repairs
the cache. The fourth checks independent files for two aliases sharing a pin. Windows and Linux
reserve private extraction cache seeding for three or more candidates.
Two direct extractions may cost extra decompression.

Keep these results separate from process I/O totals. Compare both seeded
and empty-cache project profiles with the paired counters above before
drawing conclusions about the effect on complete installations.

#### Paired install time and peak memory (PERF-021)

The following comparison reuses the per-round samples from
[run 52355831210 at c23b68e9](https://github.com/mkusaka/modpkg/actions/runs/52355831210).
For each measured pair, `bench-project.py` subtracts npm 12.2.3 from mod
before computing the median. The `median_mod_minus_npm` fields are
`elapsed_ms` and `max_rss_bytes`. The table converts peak memory to KiB.
Negative values indicate lower time or memory for mod.

Each cell lists seeded offline / empty-cache results for three measured
pairs per condition. The separately seeded warmup pair is excluded.
Installation order alternated by pair. All six project and host combinations
had identical tree and public and hidden lock digests across the two cache
conditions. The empty-cache trials include registry requests.

| Runner | Project | Paired elapsed change (ms) | Paired peak memory change (KiB) |
| --- | --- | ---: | ---: |
| [Linux x64](https://github.com/mkusaka/modpkg/actions/runs/52355831210/job/161934935445) | lowdb | −616.94 / −912.81 | −192,504 / −155,760 |
| Linux x64 | checkout | −3,371.22 / −3,380.47 | −438,660 / −349,420 |
| [macOS arm64](https://github.com/mkusaka/modpkg/actions/runs/52355831210/job/161934935365) | lowdb | −490.89 / −1,046.93 | −189,456 / −154,528 |
| macOS arm64 | checkout | −1,483.89 / −1,556.30 | −457,984 / −375,248 |
| [Windows x64](https://github.com/mkusaka/modpkg/actions/runs/52355831210/job/161934934889) | lowdb | −6,433.92 / −7,840.75 | −166,192 / −123,604 |
| Windows x64 | checkout | −87,728.14 / −95,090.62 | −336,988 / −300,316 |

A second [release run at 5fa9d4ae](https://github.com/mkusaka/modpkg/actions/runs/52381908621)
repeated all 36 measured pairs with the same cache order in the table.
Each host and project again matched the installed tree and both lock
digests across cache conditions. All 12 paired medians were lower for
mod on both metrics. Keep the runs separate because hosted machines
and registry response times vary.

| Runner | Project | Paired elapsed change (ms) | Paired peak memory change (KiB) |
| --- | --- | ---: | ---: |
| [Windows x64](https://github.com/mkusaka/modpkg/actions/runs/52381908621/job/162024332777) | lowdb | −12,363.85 / −8,047.62 | −166,520 / −121,188 |
| Windows x64 | checkout | −103,659.68 / −118,449.96 | −335,928 / −300,384 |
| [Linux x64](https://github.com/mkusaka/modpkg/actions/runs/52381908621/job/162024333120) | lowdb | −621.77 / −934.92 | −194,792 / −157,916 |
| Linux x64 | checkout | −3,367.83 / −3,661.26 | −436,788 / −358,796 |
| [macOS arm64](https://github.com/mkusaka/modpkg/actions/runs/52381908621/job/162024333253) | lowdb | −511.82 / −1,027.87 | −189,536 / −134,112 |
| macOS arm64 | checkout | −1,839.29 / −3,204.47 | −467,888 / −407,520 |

These whole-process measurements include startup with scripts disabled.
Three pairs per condition on shared runners provide limited evidence about
variation. The comparison cannot attribute a difference to one optimization.

#### Variation across individual install pairs

[Run 52389394559 at d5076d81](https://github.com/mkusaka/modpkg/actions/runs/52389394559)
completed 11 of 12 project and cache combinations across three hosts.
Each complete row in the logs has three measured pairs after one warmup.
Recomputing the paired differences from those samples reproduced all 22
elapsed time and peak memory medians. The installed tree and both lock
digests matched for all five host and project combinations with both
cache conditions.

Time ranges use the same mod minus npm convention as the medians above.
The last column reports the smallest reduction in peak memory for each
condition, seeded offline / empty cache.
In all 33 reported pairs on the hosts below, mod took less time and used
less peak memory.

| Runner | Project | Offline change (ms) | Empty-cache change (ms) | Minimum peak memory reduction (KiB) |
| --- | --- | ---: | ---: | ---: |
| [Linux x64](https://github.com/mkusaka/modpkg/actions/runs/52389394559/job/162049824094) | lowdb | −425.57 to −411.28 | −693.79 to −654.49 | 191,460 / 154,576 |
| Linux x64 | checkout | −2,236.69 to −2,202.91 | −1,943.43 to −1,532.58 | 429,324 / 337,104 |
| [macOS arm64](https://github.com/mkusaka/modpkg/actions/runs/52389394559/job/162049823720) | lowdb | −620.10 to −562.44 | −1,262.40 to −756.59 | 187,504 / 154,032 |
| macOS arm64 | checkout | −2,652.73 to −2,000.44 | −3,241.82 to −3,004.91 | 455,040 / 384,432 |
| [Windows x64](https://github.com/mkusaka/modpkg/actions/runs/52389394559/job/162049824347) | lowdb | −13,610.59 to −9,132.09 | −15,917.31 to −9,316.07 | 166,484 / 118,756 |
| Windows x64 | checkout | −155,612.45 to −148,507.81 | Unavailable | 324,928 / Unavailable |

The Windows job failed during the first measured empty-cache npm install
of actions/checkout. It exceeded the 180-second command limit after the
offline warmup. The seeded npm median for that project was 162.87 s.
No cold result or comparison of checkout digests between cache conditions
is available on Windows. The revised harness allows 300 s per command for
both clients on that Windows project and 15 s more for helper cleanup.
These figures predate the timeout change.

The separate 4,198,400-byte snapshot probe in these jobs again recorded
514 reads and 513 writes with 8 KiB buffers versus 66 and 65 with 64 KiB
buffers in every one of eight pairs per host. Linux kernel counts agreed
with file counters. Median copy times (8 KiB / 64 KiB) were
9.507 / 8.047 ms on Linux x64,
14.468 / 11.133 ms on macOS arm64,
11.263 / 8.921 ms on Windows x64.
Copy timings exclude installation and cannot explain the project-level
ranges. The latter include startup and, with an empty cache, network time.

### Queued registry identities (PERF-006)

```sh
cargo test --locked -p modpkg-pacote --lib verified_waiters -- --nocapture
```

This Linux probe uses an ephemeral loopback CA, two registry paths and
synthetic bearer tokens. The server holds the first request until three
callers sharing a cache and SHA-512 address have queued. Two callers also
supply SHA-256. Only the owner receives HTTP 401. The server checks the
exact authorization header on each request, including the successful
retry by a waiter under its own registry path. All three waiters must
receive the original verified tarball. A warm read checks the bytes
again. A disallowed source must still fail before cache access.

Five fresh test processes on Linux x86-64, Intel Xeon Platinum 8573C,
Rust 1.101.0 (development profile) and OpenSSL 3.5.10 each made two
cold GETs and zero warm GETs. Median cold time was 127.406 ms for four
callers including coordination. One warm read took 0.557 ms at the median.
Both timers exclude certificate generation. Median peak RSS over the
whole test process tree, including fixture setup, was 19,200 KiB using
Linux child resource accounting. These measurements check isolation
and request counts. They do not compare download speed.

### TLS and scoped registry pools

Use Python 3.12+, OpenSSL 3 and the pinned npm CLI. The test creates a
temporary CA and a server certificate for the IPv4 loopback address.
The isolated child processes receive the CA via npm_config_cafile.
Neither system trust nor user configuration is modified.

```sh
for origins in 1 2; do
  python3 tools/bench.py target/release/mod "$oracle" --count 24 \
    --origins "$origins" --keep-alive --tls --compare-serial --resources --runs 3
done
```

Two origins use separate ports for @pool0 and @pool1. The server counts
each accepted connection and each correctly routed GET. Serial mod must
reuse one connection per origin. All warm runs, including the npm oracle,
must make no connections. The wall time includes process startup, archive
fetch, extraction and lock handling, excluding certificate generation.

[Linux job 161383576706](https://github.com/mkusaka/modpkg/actions/runs/52188865173/job/161383576706)
on 265fb30 matched all 36 installations. Cold trials fetched 24 archives
each, including 12 from each registry in the two-origin case. There were
no connections during offline replay. The serial mode used one connection
per origin on each cold run.

| Origins | CLI | Cold connections per trial | Cold median (ms) | Offline median (ms) |
| ---: | --- | --- | ---: | ---: |
| 1 | npm | 15, 15, 15 | 341.91 | 257.23 |
| 1 | mod-serial | 1, 1, 1 | 46.57 | 4.96 |
| 1 | mod | 8, 8, 8 | 49.40 | 4.35 |
| 2 | npm | 24, 24, 24 | 358.04 | 259.29 |
| 2 | mod-serial | 2, 2, 2 | 48.04 | 5.23 |
| 2 | mod | 9, 9, 8 | 48.09 | 4.44 |

### Empty-cache registry runs

Add `--cold` to the bench-project.py replay command to allow registry
requests on the two digest-pinned project inputs. Pair zero still uses
isolated copies of the seed cache offline. Every measured invocation gets
a new home, an empty cache and an empty installation directory, and must
reproduce the offline tree and public and hidden lock bytes. The option
does not change the default offline replay. The host DNS, OS page cache
and registry CDN are outside the benchmark's control.

[Linux release job 161387844674](https://github.com/mkusaka/modpkg/actions/runs/52190194294/job/161387844674)
at e47ac99 measured three pairs per condition with npm 12.2.3, scripts
disabled and alternating process order. Medians include CLI startup.
The two cache conditions matched each other and the npm oracle, including
the bytes of both lockfiles. These shared-runner results do not control
for upstream service latency or network contention.

| Project | Entries | Cache | npm ci (ms) | mod ci (ms) |
| --- | ---: | --- | ---: | ---: |
| typicode/lowdb | 819 | Offline seeded | 667.38 | 241.40 |
| typicode/lowdb | 819 | Empty | 1014.55 | 318.06 |
| actions/checkout | 16734 | Offline seeded | 2791.44 | 497.52 |
| actions/checkout | 16734 | Empty | 4381.59 | 2108.79 |

Release CI runs both real project inputs on Linux, macOS and Windows.
Each runner fetches the pinned revision once, materializes just the
manifest and public lock with git show and checks the raw digests before
timing. Windows runs the native executable directly. Compare the tools
within a runner, since executable shims, modes, path handling, caches and
resource counters vary across systems. The runner-specific npm tree is
the reference for every condition on that runner.

### In-flight registry archives (PERF-005)

On [Linux release 51ed2b2](https://github.com/mkusaka/modpkg/actions/runs/52258639165/job/161606799961),
`python3 tools/bench-buffering.py target/release/mod` held back the last byte
of two concurrent responses from a loopback registry. The probe sampled
the CLI process through `/proc` while neither archive could pass integrity
verification. Both extracted files matched their deterministic source
bytes after release. Each row is one cold process.

| Payload per package | Bytes sent across both requests | Anonymous spool bytes | Peak RSS at sampling (bytes) |
| --- | ---: | ---: | ---: |
| 3 MiB | 6,293,941 | 0 | 16,068,608 |
| 8 MiB | 16,782,893 | 16,782,893 | 13,840,384 |
| 24 MiB | 50,347,547 | 50,347,547 | 13,856,768 |

The probe observes compressed bytes in the child's private regular files.
Peak RSS includes other CLI allocations and covers only the interval up
to the sampling point. It excludes subsequent extraction and kernel file
cache. The 4 MiB boundary itself is tested in
`crates/cli/tests/pipeline_buffers.rs`.

### Incremental dependency edits (PERF-008)

Use `--dev-parent` with both `bench-incremental.py` and the incremental
report checker to compare a shared production target, one conflicting
nested leaf, and the same conflict with a second direct dev package.
The last case requires `dev-parent-batch-omit-two` and
`dev-parent-batch-restore-two` rows for npm, mod and forced restaging.
Each trial compares the complete tree and both locks, checks the nested
version after restoration and rejects registry connections after seeding.
The optimized path requires every direct dev package to move in the same
direction. The additional `dev-parent-mixed-` rows replace the flat
sibling with a second dev parent that uses the existing production
version of the same dependency. The conflicting parent still requires
a private version. In the `dev-parent-combined-` rows this parent also
requests a second, unchanged production package. Its nested leaf moves
with the parent while both top-level targets must stay intact.
All other dev parents must resolve every edge to a
stable top-level production dependency. Multiple nested conflicts,
scoped dev edits and partial batches still use ordinary staging.

[Release run on c51b4b6e](https://github.com/mkusaka/modpkg/actions/runs/52505203962/job/162436940229)
used four production packages with 4,096-byte assets. In all 12 mod
trials, the eight retained files were unchanged, compared with 16,556
bytes replaced per forced restage. Both paths matched npm with zero
connections after seeding. The median times below are for three trials
per row. Keeping files reduced writes but took 0.18–0.36 ms longer.

| Volume | Edit | npm ms | mod ms | Forced restage ms | mod / restage block outputs |
| --- | --- | ---: | ---: | ---: | ---: |
| ext4 | Omit | 175.405 | 4.297 | 4.096 | 8 / 72 |
| ext4 | Restore | 183.652 | 4.312 | 3.955 | 56 / 120 |
| XFS | Omit | 178.828 | 4.226 | 3.967 | 8 / 72 |
| XFS | Restore | 188.706 | 4.206 | 4.024 | 56 / 120 |

Run `python3 tools/bench-incremental.py target/release/mod /path/to/npm-cli.js`
with npm 12.2.3. A loopback registry seeds separate caches and a common
public lock. The default fixture has 24 production packages and one dev
package. In three offline trials the probe alternates client order and
checks all installed paths, modes, file bytes, both locks and package.json
against npm after each phase. It counts a production file as changed if
its device, inode, modification timestamp or size changed. Linux block
output counts come from `getrusage(RUSAGE_CHILDREN)` for one client at a
time. These counters include writes outside node_modules.

The two-leaf fixture has two direct production parents, each requesting
both hoisted leaves, plus one development dependency. The admission check
now examines surplus locations in memory. Each retained package must
still pass archive verification and the dependency edge checks. A changed
mode forces the restaging control to replace all production files.

A Linux debug run with npm 12.2.3, `--count 4 --bytes 4096 --runs 3`
recorded these medians. The runner was also compiling other targets, so
the timings are descriptive only. All trials matched both lockfiles and
the npm snapshot. None made a new registry connection.

| Operation | mod ms | Restage ms | Files replaced by npm / mod / restage | Bytes replaced by restage |
| --- | ---: | ---: | ---: | ---: |
| Omit dev | 92.61 | 104.09 | 0 / 0 / 8 | 16,692 |
| Restore dev | 84.77 | 167.40 | 0 / 0 / 8 | 16,692 |

A second graph replaces one shared edge per parent with a two-package
cycle. Only the first hoisted node has incoming edges from direct
dependencies. Arborist's flags distinguish a reachable cycle from an
unreferenced pair. Each retained parent must have the same complete set
of production requests as the cached payload. Each request must still
resolve to a verified package at its original top-level location.

Under the same Linux debug settings, the cycle retained all eight files
in three omission and three restoration runs. Both lockfiles and the
snapshot matched npm. There were no additional registry connections.

| Operation | mod ms | Restage ms | Files replaced by npm / mod / restage | Bytes replaced by restage |
| --- | ---: | ---: | ---: | ---: |
| Omit dev | 94.69 | 202.92 | 0 / 0 / 8 | 16,728 |
| Restore dev | 42.63 | 115.54 | 0 / 0 / 8 | 16,728 |

[Before partial publication](https://github.com/mkusaka/modpkg/actions/runs/52258639165/job/161606799961),
the native CLI rewrote all 48 production files (1,573,896 bytes) when
omitting or restoring one development package. Median block outputs on
both ext4 and XFS were 3,280 for omission and 3,416 for restoration.

[With serial verification](https://github.com/mkusaka/modpkg/actions/runs/52259812082/job/161610623500),
both filesystems retained all 48 files across every edit. A separate
same-length payload mutation triggered clean extraction and restored the
expected bytes. In the table, times and output counts are medians from
the same Linux runner. The npm client was 12.2.3.

| Filesystem | Edit | npm ms | mod ms | npm output blocks | mod output blocks |
| --- | --- | ---: | ---: | ---: | ---: |
| ext4 | Unchanged | 195.19 | 3.80 | 40 | 0 |
| ext4 | Version only | 196.13 | 3.97 | 40 | 16 |
| ext4 | Omit one | 198.88 | 9.28 | 40 | 16 |
| ext4 | Restore one | 209.48 | 9.25 | 176 | 152 |
| XFS | Unchanged | 198.93 | 3.78 | 40 | 0 |
| XFS | Version only | 196.61 | 4.04 | 40 | 16 |
| XFS | Omit one | 196.00 | 9.37 | 40 | 16 |
| XFS | Restore one | 205.50 | 9.41 | 176 | 152 |

The previous native omit and restore runs took 6.85–6.94 ms. Shared
runner variation limits timing comparisons across jobs. The consistent
change is the elimination of retained-file rewrites.

Partial publication covers offline installs on Linux and macOS with
`--ignore-scripts` and up to 16 direct edits in a flat
registry graph with SHA-512 pins. Direct dependencies can be added and
development dependencies can be omitted in the same transaction. Both
directions share the same edit budget. Direct declarations may use exact versions or
satisfying semver ranges. Every existing package must pass
registry checks, archive integrity, file comparison and mode checks.
A package can declare non-install commands such as test or lint.
The script map must contain only strings and must not declare preinstall,
install, postinstall or prepare. Packages with install markers or
malformed command metadata still require full staging. An offline
comparison checks file identity, complete trees and both locks while
omitting and restoring development packages with test and lint scripts.
Unsupported inputs continue through normal staging. The transaction
pins the old and new lock files and each changed package before performing
exclusive directory moves and a hidden lock exchange. The
[rollback tests](../crates/arborist/src/arborist/reify/partial.rs) cover
interrupted additions and removals, stale plans and conflicting changes
to the package or lock during recovery.

The shared production fixture gives every parent a semver dependency on
the same top-level leaf. Both endpoints must also be ordinary direct
production dependencies and remain installed throughout the edit. The
verified archive manifest must agree with the lock declaration and each
Arborist edge must resolve to the expected retained package. A redirected,
overridden, aliased, omitted or missing endpoint requires full staging.
The probe compares `shared-omit-one` and `shared-restore-one` against npm and
a forced restage with one deliberately incorrect mode. Outside the timed
samples, it mutates the shared leaf and corrupts a parent cache entry to
check recovery.

In three rotating trials on a shared Linux development host (Ohm debug
build, 24 production packages with 65,536-byte assets, npm 12.2.3), both
edits retained all 48 production files. Forced staging replaced all 48
(1,574,885 bytes). Median output blocks fell from 3,280 to 16 for omission
and from 3,416 to 152 for restoration. Both trees and lockfiles matched
npm with zero additional registry connections. These are write counts,
not a release latency comparison.

On macOS, the live tree and stage must share a device. Proposed additions
must be absent under the volume's actual case and normalization rules.
A temporary directory inside the stage tests exclusive renames, collision
handling, lock exchange and file identity. A failed probe forces ordinary
staging before any package is skipped. Read-only descriptors use no-follow
and nonblocking opens with identity checks on both sides of each open.
The macOS platform job exercises rollback and runs the same npm comparison
with one worker and with the default concurrency.

An explicit empty object in `dependencies`, `optionalDependencies`,
`peerDependencies` or `peerDependenciesMeta` contributes no edges.
Nonempty maps, arrays and other malformed values still force ordinary
staging. For example, the npm 12.2.3 distribution includes an empty
`dependencies` object in aproba 2.1.0, smart-buffer 4.2.0 and yallist 4.0.0.

The empty-map case in `bench-incremental.py` omits and restores two dev
packages alongside four production packages. A local Linux development
build with 4,096-byte assets replaced eight production files (16,965 bytes)
on each transition before this change. With empty maps accepted, both
the default and single-worker settings retained all eight. Both transitions
matched npm 12.2.3 across the installed tree and both lockfiles, with no
new registry connections. This single run measures file reuse only.

The same [release job 161872405373](https://github.com/mkusaka/modpkg/actions/runs/52337618534/job/161872405373)
confirmed zero production file replacements in both directions on ext4
and XFS, for both default and single-worker installs. Omission recorded
eight output blocks and restoration 280 for both worker settings on
both filesystems.

[Mixed edit replay on af1e3493](https://github.com/mkusaka/modpkg/actions/runs/52277535232/job/161669391196)
used two npm-generated checkout states. The first included a development
package missing from the second installation. The second checkout added
a required production dependency and omitted development packages.
Before publication, corrupting the new archive had to fail with
`EINTEGRITY`, retain the old installation and leave no transaction
directories. With the verified archive restored, both serial and default
mod matched npm 12.2.3 on ext4 and XFS. All eight files in the four
unchanged packages retained their device, inode, modification time and
size. Both locks and all installed entries matched the oracle, with no
additional registry connections. This replay checks correctness and
reuse separately from the timed single-direction trials.

[Same-runner comparison with bounded verification](https://github.com/mkusaka/modpkg/actions/runs/52261335321/job/161615676831)
rotated the order of npm, default mod and mod with
`--maxsockets=1` across three trials. All three used separate caches.
Verification uses the extraction worker budget with a ceiling of four
concurrent snapshots. Both native settings retained 48 production
files, made no network connections during edits and recorded 16 output
blocks for omission and 152 for restoration.

| Filesystem | Edit | npm ms | mod one worker ms | mod default ms |
| --- | --- | ---: | ---: | ---: |
| ext4 | Omit one | 237.46 | 11.53 | 8.62 |
| ext4 | Restore one | 246.54 | 11.41 | 8.49 |
| XFS | Omit one | 239.15 | 11.37 | 8.33 |
| XFS | Restore one | 246.19 | 11.41 | 8.44 |

These medians describe the complete install command on a small Linux
fixture. A different package mix, worker budget or filesystem may change
the balance between verification time and saved writes.

[The nested-file replay](https://github.com/mkusaka/modpkg/actions/runs/52261722183/job/161617014464)
also passed on both filesystems. Each retained package stored its asset
under `lib/data` with a caret production range and a tilde dev range in
the project manifest. This untimed pass checked same-length corruption,
an executable bit, a hardlink, a symlink, restricted directory permissions
and a redirected parent directory. The repaired project matched npm and
the external directory stayed intact. The dependency graph remained
flat. Nested node_modules still require ordinary staging.

[Corrupt-cache checks](https://github.com/mkusaka/modpkg/actions/runs/52262534160/job/161619683494)
changed one required archive while leaving its installed files intact.
The default and serial clients returned `EINTEGRITY` without changing
either lock, any installed file, or the retained file identities. After
restoring the verified bytes both clients completed the edit offline and
matched npm. [Scoped sibling coverage](https://github.com/mkusaka/modpkg/actions/runs/52262968324/job/161621110418)
adds a retained package under a real scope directory. A redirected scope requires
ordinary staging. For a previously absent scope, publication pins all
planned children and moves the directory once without replacing an
existing entry. The reifier checks the membership through the pinned
directory before publication, before exchanging locks and before
rollback. Unexpected children prevent retirement into disposable staging. For a dev-only scope, npm keeps the
empty parent directory after omitting its last child. The reifier can
now retain that parent and restore its child on a later install. An
empty scope must be a real, correctly permissioned directory receiving
an explicit addition. Unclaimed empty scopes and unexpected entries
invalidate the plan. The offline last-child replay compares the scope
inode, retained file identities, both locks and complete installed tree
on omission and restoration.

[The two-edit replay](https://github.com/mkusaka/modpkg/actions/runs/52263582837/job/161623136239)
removed and restored two dev packages together on ext4 and XFS. The
nested fixture included a scoped production package and checked its
retained file identities after each edit. [Eight transaction and inventory
tests](https://github.com/mkusaka/modpkg/actions/runs/52263582949/job/161623137580)
also passed. A collision on the second move reversed the first move
without replacing the conflicting directory. A collision during rollback
still allowed earlier packages to be restored. The unrecovered prior
contents remained in the recovery directory reported by the command.

[Production addition coverage](https://github.com/mkusaka/modpkg/actions/runs/52265527254/job/161629494282)
uses a new manifest and public lock from npm to promote a previously
omitted development dependency. The default and serial clients refused a
corrupt archive for that addition. After recovery, the new production
package and both locks matched npm while all retained files kept their
identities.

#### Scoped edits in retained directories

The scoped replay omits and restores two development packages beneath
the same scope as a production sibling. It checks four production packages
with nested payloads against npm 12.2.3, one transition in each direction
per filesystem and client. Both the default and serial native clients
matched npm's complete tree and lockfiles on ext4 and XFS.

[The baseline](https://github.com/mkusaka/modpkg/actions/runs/52280527219/job/161679434668)
replaced the scope directory and all eight production files (262,325 bytes)
on each transition. [The candidate on 1f452fbb](https://github.com/mkusaka/modpkg/actions/runs/52283506305/job/161689233028)
retained all eight files and the original scope inode, as did npm.
In both native modes and on both filesystems, Linux child block outputs
fell from 552 to 8 on omission and from 824 to 280 on restoration.
npm recorded 24 and 296 respectively. These single observations measure
write activity. They do not establish a latency improvement.

The reifier pins each edited scope under the live and recovery directories
and pins its staging parent when adding packages. Forward and reverse
moves use single-component names relative to these descriptors. If the
parent changes during rollback, the implementation preserves retired
data for recovery and reports the directory. Tests cover a redirected
scope, an unexpected staged child, and identical package names under
two scopes and the root. The replay also checks promotion, mixed edits
and recovery after a failed integrity check.

#### Direct registry aliases

[Release replay on 36c9ec6a](https://github.com/mkusaka/modpkg/actions/runs/52311960901/job/161784534627)
on an Intel Xeon Platinum 8573C compared 24 retained aliases and a single
development alias. Every leaf differed from the package name in its
manifest. The planner requires a matching `npm:` selector, one unambiguous
registry identity and an exact version or matching semver range. Retained
files still require full validation against an SRI-verified archive.

`tools/bench-incremental.py` rotated three clients over three offline
trials. One client used the same binary after changing a retained file
mode to 0600, forcing a full restage. The control includes the failed
validation check. It measures the cost of this fallback on the same
release and does not represent an older binary.

| Filesystem | Edit | npm 12.2.3 ms | Full restage ms | Partial ms |
| --- | --- | ---: | ---: | ---: |
| ext4 | Omit | 251.30 | 12.38 | 8.06 |
| ext4 | Restore | 263.16 | 12.30 | 8.26 |
| XFS | Omit | 257.39 | 13.16 | 8.05 |
| XFS | Restore | 265.84 | 13.39 | 8.42 |

The medians include startup and lock publication. All 48 retained files
kept their identities and timestamps during partial edits. Full restaging
replaced all 48 files totaling 1,573,896 bytes. Both native paths matched
npm's trees and hidden locks with zero offline connections. Mutation and
corrupt-cache tests also checked recovery and promotion to production.

#### Scoped metadata probes (PERF-009)

When Linux strace is available, `tools/bench-incremental.py` traces the
final untimed scoped promotion and omission with the same npm tree and
lock checks. It counts `%%stat`, `openat`, `close` and `renameat2` across
all threads, including startup. This differs from the pathname-only
probe because descriptor operations are part of this comparison.

The [4fd97684 baseline](https://github.com/mkusaka/modpkg/actions/runs/52289421155/job/161708999432)
and [089e49e8 candidate](https://github.com/mkusaka/modpkg/actions/runs/52289850762/job/161710432087)
each ran once per mode on ext4 and XFS. Both filesystems gave identical
counts for each mode. Each cell shows baseline / candidate.

| Mode | Stat families | Open | Close | Rename | Selected total | Failed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Default | 321 / 299 | 120 / 104 | 119 / 103 | 4 / 4 | 564 / 510 | 22 / 22 |
| Serial | 317 / 295 | 116 / 100 | 116 / 100 | 4 / 4 | 553 / 499 | 21 / 21 |

The original descriptors keep their inodes pinned. Comparing each
descriptor against its single-component name with `AT_SYMLINK_NOFOLLOW`
removed 16 temporary opens and closes per install. The planner also
reused metadata from validation when recording initial change stamps.
The four moves completed without errors in every trial. Failed probes
include ordinary lookups of absent files. These counters measure selected
system calls only and exclude the cost of tracing from timing results.

### Release rollback and retry accounting (PERF-005 and PERF-008)

[The release pipeline probe](https://github.com/mkusaka/modpkg/actions/runs/52264137920/job/161624950176)
held one registry response until an extracted sibling file appeared in
the private stage. It then returned either HTTP 404 or a same-length
archive with an incorrect digest. Both failure modes had these results.

- With two workers, `mod ci` started only the first 16 of 24 archives.
  A clean retry fetched the failed archive and the eight that had never
  started. A subsequent offline install reproduced the entire tree.
- `mod install` retained all five original project files, including
  package.json, both lockfiles and the local package contents. No inode,
  mtime, mode or content changed. Each retry fetched one archive.
  The failed attempts recorded 264 output blocks each across the process,
  which also wrote the private stage and the cache.

The same probe also exercises HTTP truncation independently of SRI.
The server declares 4,194,305 bytes, sends the complete digest-correct
tarball and closes early. In three Linux Ohm development runs, both
commands rejected the transfer with `EFETCH`. Before each retry, the
probe found the successful sibling's verified content and no entry for
the failed transfer, including in the 404 and digest-mismatch controls.
The truncated `ci` case contacted 16 of 24 packages, fetched nine on
retry and replayed offline without a request. The failed `install` kept
all five original files intact and fetched one archive on retry.

Reproduce this check with `python3 tools/test-pipeline.py target/release/mod`.

### Declared archive length (PERF-011 and PERF-014)

`cargo test --release --locked -p modpkg-cacache --lib declared_size -- --nocapture`
alternates two reads of the same 3,145,865-byte input for seven trials
each. The digest, verified bytes and initial cursor position must agree.
The test records vector capacity in bytes and median time including
integrity verification. It exercises known and unknown lengths in the
same executable.

| Linux release | Unknown capacity | Declared capacity | Unknown ms | Declared ms |
| --- | ---: | ---: | ---: | ---: |
| [2838f4c](https://github.com/mkusaka/modpkg/actions/runs/52265106603/job/161628101371) | 4,194,304 | 3,145,865 | 6.757 | 7.277 |
| [748a7bc](https://github.com/mkusaka/modpkg/actions/runs/52265527254/job/161629494282) | 4,194,304 | 3,145,865 | 3.324 | 3.303 |

The declared-size reader saved 1,048,439 bytes of vector capacity on
this input. Neither elapsed time nor process RSS showed a consistent
improvement. The reader reserves at most 4 MiB, consumes the stream to
EOF, and checks the exact byte count and SRI before exposing the archive.
Excess bytes go to a sink so the size diagnostic includes the full count.
Missing lengths retain the spooling path. Larger declarations spool
directly to disk.

## Controlled Linux comparisons

Use the npm 12.2.3 CLI script as `$oracle`. The release commands assume the
default Cargo target directory. The hosted jobs record compiler and runtime
versions, the binary digest, Linux CPU affinity and any visible cgroup v2
CPU and memory limits with `tools/bench-host.py`.

### Cross-process replay (PERF-001)

```sh
cargo test --release --locked -p modpkg-pacote --lib measure_cross_process_replay -- --nocapture
```

A parent process verifies and extracts one gzip archive containing a single
4 MiB regular file. A fresh child alternates seven pairs of warm trials.
Every timed trial starts by opening and checking the compressed archive
against its original SHA-512 pin. The control extracts into fresh staging.
The candidate opens one fixed filename without following links, copies or
clones it into its own private staging area, then checks the destination
against a full replay of the verified archive. A copy made after comparing
the source would leave a window for subsequent changes. Startup, seeding,
independent readback, mutation tests and removal are outside the timer.

[Linux release on c624efe0](https://github.com/mkusaka/modpkg/actions/runs/52301902570/job/161750593340)
checked both directions of mutation isolation, same-length corruption,
mode changes, symlinks, hard links, and missing or corrupt archives.

| Filesystem | Extract median ms | Replay median ms | Materialization |
| --- | ---: | ---: | --- |
| ext4 | 3.298 | 2.333 | Copy |
| XFS | 2.982 | 1.529 | Reflink |

On this Linux x86-64 AMD EPYC 9V74 runner, replay medians were 29% lower
on ext4 and 49% lower on XFS. These results omit cache creation and
cleanup costs. They do not establish a benefit for packages with many
small files or for a complete install.

The probe is test-only. It does not support arbitrary trees, execute
package scripts or enable a shared cache. A successful comparison still
requires decompression and full byte validation. A missing or damaged
archive cannot be recovered from the expanded candidate.

A [second Linux runner](https://github.com/mkusaka/modpkg/actions/runs/52303053046/job/161754427239)
with an Intel Xeon Platinum 8573C gave a different result on XFS. Median
replay was 2.111 ms versus 2.225 ms for extraction on ext4, but 2.762 ms
versus 2.052 ms on XFS. A reflink alone does not predict a faster validated
result.

#### Seeding and file count

[The next release probe](https://github.com/mkusaka/modpkg/actions/runs/52304926035/job/161760752851)
on an AMD EPYC 9V74 runner compared one file with 256 files of 16 KiB each. The
child verified every byte in each output. The parent measured seven seed
operations, each comprising archive verification, extraction and moving
the result into place. The last seed survived for the child's seven pairs.
The numbers exclude cleanup.

| Filesystem | Files | Seed ms | Extract ms | Replay ms |
| --- | ---: | ---: | ---: | ---: |
| ext4 | 1 | 4.056 | 4.048 | 2.827 |
| ext4 | 256 | 10.872 | 10.900 | 16.610 |
| XFS | 1 | 3.532 | 3.636 | 1.715 |
| XFS | 256 | 11.717 | 12.717 | 29.763 |

Replay with many files was slower on both filesystems. Even with one
file, seeding a separate cache has a cost that one reuse did not recover.

#### Descriptor-based candidate

```sh
cargo test --release --locked -p modpkg-pacote --lib extracted::stage:: -- --nocapture --test-threads=1
```

A second experiment uses one 4 MiB payload alongside a package manifest.
The caller supplies an open directory. A candidate can contain at most
eight regular non-executable files totaling 32 MiB, including at least one
file of 4 MiB or more. The probe pins the source descriptors before
copying a bounded byte range. It validates the private staged tree
against the verified archive, including names, type, mode and contents.
An unsupported directory, extra or missing file, link, changed mode or
changed content triggers fresh extraction in a separate temporary parent.
A bad archive fails even if the caller supplies a candidate.

| Filesystem | Extract ms | Bounded replay ms |
| --- | ---: | ---: |
| ext4 | 4.117 | 2.790 |
| XFS | 3.706 | 1.940 |

These seven alternating pairs start with in-memory compressed input and
include verification. They exclude seeding and cleanup. The bounded API
is opt-in under `modpkg_pacote::extracted::stage::stage_verified` on Linux.
It neither writes a persistent cache nor selects a candidate automatically.
The caller owns retention and supplies a directory descriptor. The CLI
continues to use the per-install cache by default.

[The public API run on 38e2459b](https://github.com/mkusaka/modpkg/actions/runs/52306951213/job/161767621788)
also called the bounded implementation from an independent reader.
It reused the one-file candidate and rejected the 256-file candidate.
Both outputs passed byte and mutation checks. On this AMD EPYC 7763
runner, the two-file bounded medians were 3.999 to 2.732 ms on ext4 and
3.632 to 1.696 ms on XFS. Unrestricted 256-file replay again took longer
than fresh extraction, 15.964 versus 11.027 ms on ext4 and 37.861 versus
14.222 ms on XFS.

#### Paired archive pins

```sh
python3 tools/bench.py target/release/mod "$oracle" --count 6 --unique 3 --mixed-integrity --extra-files 4 --file-bytes 262144 --runs 3 --resources
```

The same job exercised three pairs of aliases. Each pair shared a SHA-512
digest, and one member also specified a weaker SHA-256 digest. Only the
preferred digest groups candidates. Each original integrity string is
verified independently and the extraction cache still requires identical
compressed bytes. The release CLI and npm 12.2.3 ran fresh and offline
installs, including the hidden lock in every tree comparison.

| Filesystem | CLI | Cold ms | Offline ms | GETs per cold trial |
| --- | --- | ---: | ---: | ---: |
| ext4 | mod | 23.63 | 21.41 | 3 |
| ext4 | npm | 431.37 | 383.64 | 6 |
| XFS | mod | 24.10 | 20.49 | 3 |
| XFS | npm | 415.29 | 366.78 | 6 |

All three offline trials per condition made zero requests. These medians
include process startup and do not isolate the effect of extraction reuse.

### Small repeated archives (PERF-001)

For a repeated archive on Unix with at most 64 KiB in final regular
files, the per-install cache captures those bytes in one allocation.
It reads only the private extraction after filtering and duplicate
handling. Each alias must still present the exact archive. Replay
creates independent files exclusively and applies the private files'
final modes. The eight-slot cache can retain at most 512 KiB of extra
payload. Failed capture and larger archives use ordinary disk replay.

```sh
cargo test --release --locked -p modpkg-pacote --lib measure_small_alias_replay -- --nocapture
```

The probe rotates direct extraction, disk replay and packed replay over
nine rounds. A tarball expands to sixteen 4 KiB files with alternating
executable modes. Each trial includes verification per alias, any cache
population, replay and private cache cleanup. Separate readback checks
every file and mode, then edits each destination to detect shared state.

A local release build of the extraction module on Linux x86-64, ext4
and Rust 1.101.0 gave these medians of five independent run medians.

| Aliases | Direct extraction (ms) | Disk replay (ms) | Packed replay (ms) |
| ---: | ---: | ---: | ---: |
| 2 | 0.815 | 1.663 | 1.517 |
| 8 | 3.495 | 4.203 | 3.373 |

For eight aliases the cache opened 16 private source files once instead
of 128 times. Packed replay beat disk replay in three of five runs at
both alias counts. Direct extraction was faster every time at two
aliases. The expanded size becomes known only after the initial
extraction. These shared-host results do not justify predicting that
size from an unverified gzip trailer or bypassing archive checks.

On Linux, Arborist now requests extraction reuse only for a preferred
digest seen at least three times in the inventory. This count is an
upper bound before platform and development omissions. Requests still
go through the same fetcher, with each original SRI checked before
extraction. Other platforms retain their two-entry threshold.

A second local ext4 comparison ran three sets of ten alternating
two-alias pairs. Each cell is the median of the three run medians.
For the larger layouts the packed path is ineligible.

| Files per archive | Direct extraction (ms) | Disk replay (ms) |
| --- | ---: | ---: |
| 16 × 4 KiB | 1.067 | 2.069 |
| 4 × 256 KiB | 1.928 | 2.376 |
| 1 × 4 MiB | 6.683 | 8.758 |

The Linux [release job 161872405373](https://github.com/mkusaka/modpkg/actions/runs/52337618534/job/161872405373)
on 46a1458a used an AMD EPYC 7763, four visible CPUs and Rust 1.100.1.
The same probe ran on fresh ext4 and reflink-enabled XFS images. Each
small layout ran nine rotating trials and each larger layout ran ten.
The columns give separate medians in milliseconds.

| Filesystem | Aliases | Files per archive | Direct | Disk | Packed |
| --- | ---: | --- | ---: | ---: | ---: |
| ext4 | 2 | 16 × 4 KiB | 0.829 | 1.819 | 1.586 |
| ext4 | 8 | 16 × 4 KiB | 3.342 | 5.028 | 3.904 |
| ext4 | 2 | 4 × 256 KiB | 2.150 | 2.290 | n/a |
| ext4 | 2 | 1 × 4 MiB | 7.763 | 7.273 | n/a |
| XFS | 2 | 16 × 4 KiB | 0.981 | 3.734 | 2.799 |
| XFS | 8 | 16 × 4 KiB | 4.244 | 8.334 | 4.883 |
| XFS | 2 | 4 × 256 KiB | 2.128 | 2.431 | n/a |
| XFS | 2 | 1 × 4 MiB | 6.680 | 5.293 | n/a |

Direct extraction was faster for both multi-file pairs. Disk replay was
faster for the single 4 MiB file on both filesystems. Packed replay beat
disk replay for every small layout but took longer than direct extraction
in this job. The Linux threshold is a workload trade-off. The archive
count alone cannot predict the faster path.

The probe now also covers three aliases for every layout and four for
small archives. A local Linux ext4 release build of the extraction module
with Rust 1.101.0 ran five sets on an Intel Xeon Platinum 8573C. For
three aliases of the 16-file layout the medians of the five run medians
were 1.351 ms direct, 2.346 ms disk and 1.633 ms packed. Direct won
all five comparisons at both three and four aliases on this layout.
For three aliases of the single 4 MiB layout, disk replay won two of
five comparisons. These synthetic archives compress unusually well.
Test representative package contents before changing eligibility again.

### Temporary extraction limits (PERF-001)

```sh
cargo test --locked -p modpkg-pacote --lib cache_budgets_stop_before_writing_the_excess_file
cargo test --release --locked -p modpkg-pacote --lib measure_oversized_cache_candidate -- --nocapture --test-threads=1
```

A gzip archive under 4 MiB contains a single 33 MiB regular file. Each
trial starts with a fresh private extraction cache, verifies SHA-512,
extracts the file and checks every output byte. The archive fits the
compressed-input limit but exceeds the unpacked cache budget. The cache
must retain no extracted payload. The timer starts before verification
and stops after extraction, before the independent readback.

| Linux release | Bytes written per trial | Elapsed ms | Median ms |
| --- | ---: | --- | ---: |
| [354e0ac9](https://github.com/mkusaka/modpkg/actions/runs/52271987027/job/161650998445) | 69,206,016 | 29.40 / 24.80 / 23.78 | 24.80 |
| [e619a26e](https://github.com/mkusaka/modpkg/actions/runs/52274109290/job/161658001673) | 34,603,008 | 14.62 / 13.44 / 13.38 | 13.44 |

Both Linux x86-64 runners reported Intel Xeon 6975P-C and Rust 1.100.1.
Linux `/proc/self/io` reports bytes passed to write calls via `wchar`,
including temporary files. These counts do not measure physical disk
writes. The second build rejected the cache candidate at the first file
header and wrote only the ordinary extraction. Files accepted before
a later over-budget entry can still incur temporary writes. The smaller
32 MiB and 4,096-file budgets apply only to the cache. The installation
path retains its own archive limits and validation.

### Delayed fetching and offline extraction (PERF-003 and PERF-004)

```sh
python3 tools/test-bench-cpu.py
python3 tools/bench-cpu.py target/release/mod "$oracle"
```

The driver requires two visible logical CPUs. It launches the same suite
first on one CPU and then on both. These sets describe scheduler affinity,
not physical cores or reserved capacity. For each set, three runs rotate
the CLI order across npm, mod with default scheduling, and five explicit
worker limits. The loopback registry serves 16 distinct archives with four
256 KiB generated files per package. Each tool gets a fresh cache for the
cold run. Cold transfers wait 20 ms each before response headers. Explicit
worker settings hold the first wave until it fills, with a 15-second timeout.
The reported peak counts requests awaiting headers. The warm run removes
node_modules, reuses that cache and enables offline mode. Counts, complete
installation snapshots and public and hidden locks must pass the same
checks as the worker comparison. A failed affinity change, any warm
registry connection or a missing sample invalidates the report.

The warm timer includes cache lookup, integrity verification, extraction,
installation and process startup. Cold timing also includes fetching and
populating the cache. User and kernel time divided by elapsed time measures
average logical CPU use across the process. Pending requests measure a
separate quantity. Explicit limits of 1, 2, 4, 16 and 32 must produce
cold peaks of 1, 2, 4, 16 and 16. No minimum speedup is required.
This workload does not isolate decompression or predict network scaling.

[Release run on 3053d48b](https://github.com/mkusaka/modpkg/actions/runs/52270133509/job/161644781760)
used Rust 1.100.1 on a four-vCPU AMD EPYC 9V74 runner. This initial
version measured offline installs only after priming caches without added
latency. All 84 cold and offline installations matched the npm fixture.
Rows give medians across three runs, including the median of the individual
CPU-to-wall-time ratios.

| Visible CPUs | CLI | Wall ms | CPU ms | Average cores | Peak MiB |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1 | npm | 460.10 | 458.40 | 0.996 | 124.41 |
| 1 | mod, limit 1 | 108.38 | 106.92 | 0.987 | 13.00 |
| 1 | mod | 107.83 | 106.38 | 0.987 | 13.05 |
| 1 | mod, limit 2 | 109.06 | 107.64 | 0.987 | 13.99 |
| 1 | mod, limit 4 | 110.83 | 109.37 | 0.987 | 15.62 |
| 1 | mod, limit 16 | 115.19 | 113.70 | 0.987 | 22.62 |
| 1 | mod, limit 32 | 115.22 | 113.67 | 0.987 | 22.64 |
| 2 | npm | 390.27 | 515.67 | 1.318 | 127.36 |
| 2 | mod, limit 1 | 106.53 | 106.31 | 0.998 | 13.16 |
| 2 | mod | 78.55 | 152.79 | 1.945 | 14.36 |
| 2 | mod, limit 2 | 78.71 | 153.21 | 1.947 | 13.96 |
| 2 | mod, limit 4 | 79.18 | 153.34 | 1.944 | 15.62 |
| 2 | mod, limit 16 | 82.67 | 158.29 | 1.904 | 19.86 |
| 2 | mod, limit 32 | 81.49 | 157.45 | 1.930 | 21.93 |

With two available CPUs, default scheduling took 26.3% less wall time
than the serial setting while consuming 43.7% more CPU time. With one
CPU the wall-time difference was under 1%. Larger limits increased peak
memory with no clear latency benefit on these inputs. Affinity was
restricted before launching each suite. This does not reserve physical
cores or control host contention.

[The delayed comparison on 354e0ac9](https://github.com/mkusaka/modpkg/actions/runs/52271987027/job/161650998445)
used an Intel Xeon 6975P-C runner with Rust 1.100.1 and Node 24.24.0.
Each cold run fetched all 16 archives. The table shows the observed
request peaks from each of three trials and medians of process metrics.
Every explicit worker setting met the required peak at both CPU counts.

| CPUs | CLI | Pending GETs | Wall ms | CPU ms | Peak MiB |
| ---: | --- | --- | ---: | ---: | ---: |
| 1 | npm | 15 / 15 / 15 | 490.71 | 465.50 | 130.26 |
| 1 | mod, limit 1 | 1 / 1 / 1 | 435.45 | 106.45 | 13.57 |
| 1 | mod | 8 / 8 / 8 | 151.64 | 109.02 | 20.13 |
| 1 | mod, limit 2 | 2 / 2 / 2 | 266.69 | 105.87 | 14.79 |
| 1 | mod, limit 4 | 4 / 4 / 4 | 191.79 | 108.31 | 16.60 |
| 1 | mod, limit 16 | 16 / 16 / 16 | 136.85 | 110.40 | 23.75 |
| 1 | mod, limit 32 | 16 / 16 / 16 | 136.63 | 110.45 | 23.70 |
| 2 | npm | 15 / 15 / 15 | 384.20 | 456.90 | 130.30 |
| 2 | mod, limit 1 | 1 / 1 / 1 | 436.52 | 109.47 | 13.62 |
| 2 | mod | 8 / 8 / 8 | 100.01 | 112.01 | 19.98 |
| 2 | mod, limit 2 | 2 / 2 / 2 | 225.71 | 109.22 | 14.53 |
| 2 | mod, limit 4 | 4 / 4 / 4 | 136.57 | 108.95 | 16.67 |
| 2 | mod, limit 16 | 16 / 16 / 16 | 81.74 | 112.53 | 23.45 |
| 2 | mod, limit 32 | 16 / 16 / 16 | 82.79 | 113.00 | 23.17 |

On two CPUs, the default scheduler took 100.01 ms with eight pending
requests. The 16-worker configuration took 81.74 ms and used 3.47 MiB
more peak memory. Requesting 32 workers still produced a peak of 16.
The cold measurements include the fixture's first-wave synchronization
for explicit worker counts. Neither npm nor the default scheduler waits
at that barrier.

In the **separate offline runs** on those same two CPUs, serial mod took
99.59 ms and default mod took 51.54 ms at 0.998 and 1.940 average busy
cores respectively. npm took 309.69 ms. Offline trials made no registry
connections. The 16-worker setting took 55.70 ms with 19.59 MiB peak
memory versus 14.27 MiB for default scheduling. These results do not
justify raising the default limit for every workload.

### Sustained mixed-delay queues (PERF-010)

```sh
python3 tools/bench.py target/release/mod "$oracle" --compare-workers \
  --count 257 --runs 3 --delay-ms 5 --delay-every 5 --resources
```

This workload extends the CPU probe beyond one scheduler batch. The
registry delays every fifth response by 5 ms. The explicit limits
synchronize only the first wave. Every cold explicit run must fetch each
route exactly once and drain pending requests before the next validation
batch. The probe checks the size of the final partial batch separately.

The following Linux x86-64 development run used an Intel Xeon Platinum
8573C, Ohm 1.100.0-dev and Node 24.24.0. The executable SHA-256 was
`b8928228b43229aed01fa64287121ba13bb895a4c7f0b1ed0284af633e0b74d3`.
Each column reports a separate median of three trials. Every cold run
made 257 GETs. Every offline run made zero connections. All 42 trees
and both locks matched npm.

| CLI | Cold ms | Offline ms | Cold peak KiB | Offline peak KiB |
| --- | ---: | ---: | ---: | ---: |
| npm 12.2.3 | 4,292.03 | 2,009.41 | 157,696 | 116,988 |
| mod default | 549.75 | 194.89 | 32,788 | 26,128 |
| mod limit 1 | 2,526.66 | 391.41 | 26,164 | 25,696 |
| mod limit 2 | 1,137.80 | 241.55 | 27,044 | 25,676 |
| mod limit 4 | 732.74 | 178.77 | 27,880 | 25,900 |
| mod limit 16 | 743.04 | 246.94 | 32,108 | 27,884 |
| mod limit 32 | 1,392.94 | 232.72 | 32,108 | 27,976 |

At requested limits of 16 and 32, the ceiling was 16 with batches of
128, 128 and one. Pending GETs peaked at 16, 4 and 1 in each limit-16
trial and at 16, 3 and 1 in each limit-32 trial. These peaks count
requests waiting for response headers. They cannot identify the
scheduler's internal worker count. The host was shared with builds,
so compare timing and memory again in release CI before tuning limits.

### Global update manifest opens (PERF-009)

```sh
python3 tools/bench-global-opens.py "$before" "$after" --npm-cli "$oracle"
```

This Linux probe counts opens of three installed `package.json` files.
The loopback registry serves `outer` with direct dependencies `keep@1`,
`other@2` and `util@2`. The installed `keep@1` requests `other@1` and
`util@1`. The fixture deletes its private `util@1` and edits the remaining
directories before running `update -g outer --long --json` with scripts
enabled. Each binary starts from the same restored prefix. Preview must
leave it unchanged. Both reports and the full written prefix must match
npm. The probe opens inotify watches only during each mod command and
requires alternating open and close events with no queue loss.

On 2026-12-28 UTC, Linux 6.18.64 x86_64, Node 24.24.0 and npm 12.2.3,
three alternating rounds gave identical counts for the Ohm development
binaries with SHA-256 prefixes `8d2c3393a250` and `07c40236655b`.

| Installed manifest | Preview before | Preview after | Write before | Write after |
| --- | ---: | ---: | ---: | ---: |
| Owner `keep` | 5 | 4 | 6 | 5 |
| Private `keep/node_modules/other` | 5 | 4 | 6 | 5 |
| Direct `other` (control) | 4 | 4 | 5 | 5 |

The policy check now uses the manifests read while checking directory
membership. Publication still verifies the installed tree separately.
These counts cover the watched files only and do not measure wall time.

### Listing installed trees (PERF-009)

```sh
python3 tools/bench-list.py target/release/mod "$oracle"
```

Both projects also measure fresh CLI processes with warm filesystem
caches (PERF-015). A public lock and a hidden lock disagree on one
top-level resolved URL. Each project compares a valid cache with a cache
older than node_modules. The nested project also advances just the last
leaf directory past the hidden lock timestamp. This must invalidate the
URL even though it belongs to an unrelated package. After checking npm
and mod in every state, eight rounds alternate forward and reverse order.
The changed-location control in each layout replaces the last package
key in the hidden lock with an absent sibling. Entry count, byte length
and modification time match the valid control. The public URL must win
even though the metadata looks fresh. Each listing must use the expected
URL, preserve both files and match the full graph.
The timer includes process startup and JSON output but excludes fixture
updates and verification. When tracing is available, separate runs
report successful opens of the hidden lock. A valid lock should need
one open and a lock older than node_modules should need none. A stale
leaf and a changed location are each detected after one open.

[Release measurements on c6cce777](https://github.com/mkusaka/modpkg/actions/runs/52596102227/job/162749714572)
precede the changed-location control. Across eight warm invocations on
Linux the 160-package nested inventory took a median 5.47 ms with a fresh
lock, 5.13 ms with a stale root and 5.48 ms with a stale leaf. Tracing
recorded one, zero and one hidden lock opens, respectively. The 128-package
flat inventory took 4.41 ms fresh and 4.23 ms stale. These are independent
CLI invocations with a warm filesystem cache.
Headerless caches retain the separate display-only fallback.

The two projects have 128 direct packages each. In the second project,
32 direct packages each have one nested dependency. Each listing must
agree with the expected dependency names, versions and graph, including
the npm oracle. Seven warm untraced runs measure elapsed time. A separate
optional strace pass counts pathname calls, including unsuccessful path
probes. Linux realpath performs readlink probes on ordinary directories.
These failures do not indicate invalid installations. The traced counts
depend on the depth of the project path.

[Baseline 3caba21f](https://github.com/mkusaka/modpkg/actions/runs/52267336968/job/161635475132)
and [candidate 9921c1ac](https://github.com/mkusaka/modpkg/actions/runs/52268717799/job/161640060770)
both passed the graph comparison. The candidate checks whether a package's
nested node_modules is missing before calling realpath on Linux. Existing
directories, other errors and symbolic links still use the normal path checks.

| Layout | Revision | Path calls | Metadata calls | Readlink calls | Median ms |
| --- | --- | ---: | ---: | ---: | ---: |
| 128 flat | 3caba21f | 1,832 | 274 | 1,418 | 5.36 |
| 128 flat | 9921c1ac | 1,192 | 402 | 650 | 4.13 |
| 128 flat | eed7b958 | 675 | 402 | 3 | 3.94 |
| 160 mixed | 3caba21f | 2,440 | 338 | 1,898 | 6.87 |
| 160 mixed | 9921c1ac | 1,768 | 498 | 1,066 | 5.11 |
| 160 mixed | eed7b958 | 899 | 498 | 3 | 5.27 |

For the flat workload, 128 added metadata calls avoided 768 readlink
calls. The mixed tree added 160 metadata calls and avoided 832 readlink
calls. The jobs ran on separate hosted runners with other changes between
revisions, so their timing differences cannot isolate this edit. The
3053d48b run above reproduced every listed candidate syscall count.

[The eed7b958 run](https://github.com/mkusaka/modpkg/actions/runs/52329557142/job/161844778190)
recorded 130 successful openat2 calls on the flat layout and 194 on
the mixed layout with no failures. Both layouts matched npm. The mixed
median was higher than on 9921c1ac despite fewer filesystem calls.

The Linux inventory now checks an absolute, normalized directory
path in a single kernel walk using `openat2` with `RESOLVE_NO_SYMLINKS`.
An unsupported syscall, a link anywhere in the path, or an error still
uses realpath. The project boundary and approved external directories
are checked after resolution in either case. Linux traces now include
`openat2` and `openat2_errors` alongside the readlink counts. The two
open counters are part of the pathname total and excluded from the
metadata subtotal. Failed probes may reflect unsupported kernels or
links, so compare successful calls as well as total calls.

### Ordered inventory groups (PERF-011 and PERF-012)

```sh
CARGO_PROFILE_DEV_DEBUG=0 cargo run --locked -p modpkg-arborist --example inventory-alloc
cargo test --locked -p modpkg-arborist --test inventory
```

Each run inserted 10,000 nodes with 1,000 distinct names, then checked
indexes for package aliases and funding. The distinct-name control used
10,000 different names. The first four numeric columns below refer to
repeated names. The mixed case is a separate 10,129-node workspace.
Retained and requested bytes are allocator counters. Peak RSS is the
median of three fresh workspace processes.

| Revision | Allocations | Reallocations | Requested bytes | Retained bytes | Distinct retained bytes | Mixed retained bytes | Mixed peak KiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [d7797605](https://github.com/mkusaka/modpkg/actions/runs/52315206519/job/161795576413) | 30,614 | 5,789 | 18,170,704 | 9,751,964 | 10,167,522 | 29,648,942 | 57,044 |
| [d519ad07](https://github.com/mkusaka/modpkg/actions/runs/52318414875/job/161806584609) | 23,006 | 3,885 | 17,415,904 | 9,302,572 | 10,511,634 | 29,938,150 | 57,232 |
| [024ad354](https://github.com/mkusaka/modpkg/actions/runs/52318980249/job/161808532279) | 24,910 | 3,885 | 17,461,600 | 9,348,172 | 10,511,634 | 29,942,758 | 57,116 |
| [62963ba1](https://github.com/mkusaka/modpkg/actions/runs/52320511347/job/161813784279) | 24,906 | 3,885 | 17,266,032 | 9,295,964 | 10,167,522 | 29,642,030 | 57,284 |

The baseline allocated an ordered hash set for every shared key. The next
two versions reduced allocation traffic but widened singleton entries.
The final version keeps the original two-variant layout. Shared groups
store up to 16 interned locations in insertion order and move to an ordered
hash set on the seventeenth entry. Removing all but one entry releases the
shared container. Tests check duplicate inserts, replacements, deletion of
stale snapshots and order across both transitions.

Compared with the baseline, the final version saved 5,708 allocations,
1,904 reallocations and 456,000 retained bytes in the repeated-name case.
The distinct-name control retained exactly the same bytes. The mixed
workspace retained 6,912 fewer bytes. Peak RSS rose 240 KiB between the
AMD EPYC 9V74 and Intel Xeon 6975P-C hosts. These data do not establish a
process-wide RSS improvement.

### Virtual workspace and lock memory (PERF-011, PERF-013 and PERF-015)

```sh
CARGO_PROFILE_DEV_DEBUG=0 cargo run --locked -p modpkg-arborist --example inventory-alloc
for trial in 1 2 3; do
  /usr/bin/time -f "trial=$trial workspace_peak_kib=%M" \
    target/debug/examples/inventory-alloc --workspace-rss
done
```

The counting allocator separates requests from net live bytes. The
projection cases serialize 2,001 public records and 2,000 hidden records
and compare the complete byte streams with independent expectations.
Workspace checks use 64 links and 2,000 dependencies. A reduced manifest
must invalidate the original lock flags even when the lock remains intact.
Each large run creates a new process and an independent tree with 64 links,
64 targets, 10,000 dependencies and one root. Every selected workspace and
dependency edge must resolve to its expected path. GNU time measures the
whole process including fixture construction, loading, checking the lock
and confirming the graph. The Cargo development profile and the counting
allocator differ from a production release build.

[Baseline A, 3053d48b](https://github.com/mkusaka/modpkg/actions/runs/52270133521/job/161644781471)
and [candidate B, 354e0ac9](https://github.com/mkusaka/modpkg/actions/runs/52271986853/job/161650998252)
both passed the complete projection and graph checks. B retains the
parsed lock, borrows workspace records and validates links without
allocating their targets' outgoing edge tables a second time. Public
and hidden package maps reuse the metadata keys. Hidden locks still
validate the root but skip copying its full declaration map.

| Case | Calls A | Calls B | Requested bytes A | Requested bytes B | Net bytes A | Net bytes B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Virtual load, 2,001 nodes | 44,089 | 42,087 | 6,520,855 | 5,446,349 | 4,724,927 | 4,144,295 |
| Public projection | 50,049 | 38,035 | 7,506,326 | 4,524,011 | 3,654,507 | 3,489,875 |
| Hidden projection | 50,050 | 34,026 | 7,506,334 | 4,087,889 | 3,218,489 | 3,053,753 |
| Matching workspaces | 82,568 | 69,710 | 10,483,069 | 8,560,915 | 7,210,418 | 6,513,074 |
| Edited workspaces | 81,998 | 69,140 | 10,435,698 | 8,513,539 | 7,180,439 | 6,483,095 |
| Check matching flags | 29,610 | 572 | 1,801,794 | 70,747 | 0 | 0 |
| Check edited flags | 29,610 | 572 | 1,801,794 | 70,747 | 0 | 0 |
| Load 10,129 nodes | 394,832 | 333,846 | 46,384,215 | 38,518,543 | 32,435,246 | 29,648,942 |
| Check 10,129 flags | 141,610 | 572 | 8,414,978 | 70,747 | 0 | 0 |

Calls exclude reallocations. For example, public projection also used
4,021 reallocations in A and 2,011 in B. Net bytes subtract frees,
including any inputs consumed during a measurement. The original
workspace flag check copied the package table. In B the allocation
counts for this check stayed constant as the number of leaves grew
from 2,000 to 10,000 with the same 64 workspace declarations.

| Build | CPU model | Peak RSS trials (KiB) | Median (KiB) |
| --- | --- | --- | ---: |
| A | Intel Xeon 6973P-C | 68,956 / 69,192 / 69,312 | 69,192 |
| B | AMD EPYC 9V45 | 55,872 / 56,036 / 55,940 | 55,940 |

Both jobs used Linux x86-64, four visible CPUs and Rust 1.100.1. The
observed median peak fell by 19.2%. The hosts and other code changed
between runs, and these measurements do not isolate individual edits.

#### Same-host workspace memory (PERF-011)

A same-host replay changed only Arborist between A (3053d48b) and B
(354e0ac9). The historical `inventory-alloc.rs` sources were identical.
Both Arborist libraries and examples used Rust 1.101.0 with optimization
and debug information disabled and the same prebuilt development
dependencies from the shared workspace at 46a1458a. This isolates the combined
Arborist changes from concurrent updates in other crates. It does not
measure individual edits or recreate the historical CI toolchain.

After one warmup per build, six pairs alternated A/B and B/A on the same
Linux x86-64 Intel Xeon Platinum 8573C. Each process built its own
10,129-node tree and checked its graph and flags. Linux `wait4` measured
each child's peak RSS. All allocation counts repeated exactly within
each build.

| Build | Peak RSS by pair (KiB) | Median KiB | Median ms | Load allocations | Flag check allocations |
| --- | --- | ---: | ---: | ---: | ---: |
| A | 68,828 / 68,664 / 68,808 / 68,936 / 68,844 / 68,816 | 68,822 | 1,345.13 | 394,886 | 141,664 |
| B | 55,520 / 55,456 / 55,408 / 55,640 / 55,652 / 55,640 | 55,580 | 874.82 | 333,900 | 626 |

The median paired RSS change was −13,252 KiB. Peak memory fell in all
six pairs. Loading the tree retained 32,435,246 bytes in A and 29,648,942
bytes in B, matching the historical measurements. Elapsed time increased
in two pairs under shared load, so the memory result is the basis for
retaining this implementation.

To repeat the comparison, use two scratch copies of the same workspace.
In each, replace only `crates/arborist/src` and its `inventory-alloc.rs`
example with the corresponding revision, build the example as above
and set `A` and `B` to the absolute paths of the resulting executables.

```sh
"$B" --workspace-rss
"$A" --workspace-rss
for round in 1 2 3; do
  for probe in "$A" "$B" "$B" "$A"; do
    /usr/bin/time -f "probe=$probe peak_kib=%M elapsed_s=%e" "$probe" --workspace-rss
  done
done
```

#### Workspace source storage (PERF-011 and PERF-012)

The [1686c089 run](https://github.com/mkusaka/modpkg/actions/runs/52347646957/job/161906808807)
retained 29,642,030 bytes on the 10,129-node workspace. After adding a
separate workspace request pointer, the [d969c37f run](https://github.com/mkusaka/modpkg/actions/runs/52350357780/job/161916154565)
retained 29,723,062 bytes with identical allocation counts. The increase
was eight bytes per node, even for nodes without an explicit source.

The candidate stores directory grants and validated workspace requests
in one optional allocation. An ordinary node needs neither. A node or
clone carrying either value now needs a separate two-pointer allocation.
Copying a request to a store node never copies directory permissions.

Repeat the alternating procedure above with A at d969c37f and B with
the source storage change. Run each example with no arguments for both
10,000-node controls. The local comparison used Linux x86-64, an Intel
Xeon Platinum 8573C, and Ohm debug builds without debug information.
A included an unrelated optional hidden-lock probe. B was built on top
of the later shared-edit and scheduling changes. Neither changed these
workspace and inventory fixtures.

| Metric | Separate pointers | Optional storage |
| --- | ---: | ---: |
| Workspace retained bytes | 29,723,062 | 29,642,030 |
| Workspace requested bytes | 38,592,459 | 38,511,427 |
| Distinct-name inventory retained bytes | 10,282,210 | 10,167,522 |
| Repeated-name inventory retained bytes | 9,410,652 | 9,295,964 |
| Median workspace peak RSS (KiB) | 55,510 | 55,322 |

Each workspace build made 333,648 allocations and 10,542 reallocations
in all six measured trials. Linux `wait4` reported peak RSS of 55,468,
55,532, 55,532, 55,552, 55,488 and 55,264 KiB for A and 55,264, 55,380,
55,424, 55,176, 55,264 and 55,472 KiB for B. The ranges overlap. The
repeatable result is the retained-byte reduction. These inputs do not
measure a project dominated by direct Git or URL workspace requests.

### Frozen planning and script review (PERF-011 and PERF-015)

The same allocation probe builds a 512-dependency project on disk.
It loads a matching manifest and a second manifest with one dependency
removed. Each runs with ordinary and strict script review. The strict and
ordinary plans must have the same hidden lock bytes for the same manifest.
Each plan also checks the public file, inventory, root edge count, removed
dependency and every retained package record. No registry requests or
script execution are required.

[Baseline A, e619a26e](https://github.com/mkusaka/modpkg/actions/runs/52274109250/job/161658001026)
used AMD EPYC 9V74. [Candidate B, d92f2592](https://github.com/mkusaka/modpkg/actions/runs/52274551741/job/161659492165)
used Intel Xeon Platinum 8573C. Both jobs used Rust 1.100.1 with four
visible Linux CPUs. Candidate B shares one immutable lock among planning
views, reuses the graph after read-only strict review for a matching
manifest, and borrows manifest and registry metadata during review.
Edited manifests still require an independent pruned review graph.

| Manifest | Review | Calls A | Calls B | Requested bytes A | Requested bytes B | Net bytes in either build |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Matching | Ordinary | 31,917 | 31,917 | 3,816,554 | 3,816,554 | 2,133,332 |
| Matching | Strict | 81,672 | 48,825 | 7,706,380 | 4,279,703 | 2,132,616 |
| Edited | Ordinary | 58,650 | 51,982 | 6,594,407 | 5,852,816 | 2,131,379 |
| Edited | Strict | 108,357 | 81,735 | 10,557,728 | 7,997,200 | 2,131,243 |

Strict review requested 44.5% fewer bytes for the matching manifest and
24.3% fewer for the edited one. Net retained bytes did not change. These
results cover allocator requests during planning. They do not establish
an elapsed-time or peak-memory change.

### Archive path allocations (PERF-011)

```sh
cargo run --release --locked -p modpkg-arborist --example inventory-alloc -- --extract
```

Each gzip archive contains one manifest and 1,024 small files with the
same payloads. The flat layout puts them at the package root. The nested
layout distributes them across 64 groups under six directory components.
Each extraction starts in an empty directory. Packing, checking each
payload and deleting the directory occur outside the allocator samples.
One warmup per layout precedes four alternating trials.

[Baseline f7b07e79](https://github.com/mkusaka/modpkg/actions/runs/52291782099/job/161716851687)
ran on an Intel Xeon 6975P-C. [Candidate 259dee6e](https://github.com/mkusaka/modpkg/actions/runs/52294291716/job/161725194532)
ran on an AMD EPYC 7763. Both used Linux x86-64, four visible CPUs and
Rust 1.100.1. The candidate bounds initial path reservations at 256 bytes
and reuses a destination buffer per extraction. Paths can grow past that
hint. The validation rules apply to every component.

| Layout | Allocations before / after | Reallocations before / after | Requested bytes before / after | Reduction |
| --- | ---: | ---: | ---: | ---: |
| Flat | 4,112 / 3,088 | 1,025 / 1 | 245,189 / 199,109 | 18.8% |
| Nested | 4,826 / 3,481 | 5,890 / 3 | 501,777 / 281,880 | 43.8% |

All four samples in each cell agreed. The second candidate run on
088792df below reproduced every allocation count. Net live bytes
returned to zero.
These measurements cover both changes together and do not establish
an elapsed-time improvement.

### Verified tree comparisons (PERF-008 and PERF-011)

The same `--extract` command also reports `compare_flat` and
`compare_nested` for the just-extracted directories. Each comparison
consumes an already verified private archive snapshot. Its release
explains the negative net live byte delta. The comparison still checks
every ancestor before opening each file and rejects unexpected entries
on the final walk. It reuses path buffers and records each expected
directory once, stopping at the first previously recorded parent.

A local Linux x86-64 probe using Rust 1.101.0 compiled the example's
allocation counter and extraction workload separately with the full
Pacote library in the development profile. All four samples agreed in
each layout. The table gives counts before and after buffer reuse and
directory deduplication. These are allocation measurements only.

| Layout | Allocations before / after | Reallocations before / after | Requested bytes before / after | Reduction |
| --- | ---: | ---: | ---: | ---: |
| Flat | 8,217 / 5,144 | 2,051 / 2 | 589,878 / 233,358 | 60.4% |
| Nested | 22,439 / 7,078 | 10,953 / 11 | 2,316,949 / 373,327 | 83.9% |

The [release job 161872405373](https://github.com/mkusaka/modpkg/actions/runs/52337618534/job/161872405373)
confirmed 5,144 flat and 7,078 nested comparison allocations in every
trial. Requested bytes were 233,071 and 359,955 respectively. Path
lengths and toolchains differ between the local and release probes.

### Manifest storage during installed-tree scans (PERF-011 and PERF-013)

The same `inventory-alloc` example compares 1,000 installed package
manifests and their root, without a hidden lock. Each package still opens
its own file, checks its location and parses fresh JSON. The scan reuses
only the path and byte buffers. A read buffer larger than 64 KiB is
discarded after either successful or failed parsing.

[Before, 64590a96](https://github.com/mkusaka/modpkg/actions/runs/52321223598/job/161816200011)
and [after, 9e86e503](https://github.com/mkusaka/modpkg/actions/runs/52321716606/job/161817894664)
validated every package version, source and integrity. The stale reference
uses a same-length edit of the public lock. Every case retained exactly
2,188,635 bytes after the scan.

| Public lock reference | Allocations before / after | Reallocations before / after | Requested bytes before / after |
| --- | ---: | ---: | ---: |
| None | 36,131 / 34,131 | 4,091 / 3,093 | 5,486,546 / 5,343,112 |
| Matching | 27,110 / 25,110 | 4,082 / 3,084 | 4,533,687 / 4,390,253 |
| Stale | 36,131 / 34,131 | 4,091 / 3,093 | 5,486,546 / 5,343,112 |

The difference is 2,000 allocations, 998 reallocations and 143,434
requested bytes per scan. These counters do not measure elapsed time
or resident memory.

[The next replay on 14adb229](https://github.com/mkusaka/modpkg/actions/runs/52324051297/job/161825816102)
used the existing child path to filter hidden names. It reused the logical
location when the canonical path was byte-for-byte identical, after the
normal authorization checks. The same three scans each saved another
2,000 allocations and 26,780 requested bytes with no change to retained
bytes or reallocation counts. Fresh and stale scans requested 5,316,332
bytes each. The matching-reference scan requested 4,363,473.

### Lock parsing and validated reuse (PERF-013 and PERF-015)

```sh
cargo build --locked --release -p modpkg-arborist --example lock-profile
for version in 2 3; do
  /usr/bin/time -f 'peak_kib=%M' target/release/examples/lock-profile "$version"
done
```

Each release process uses the default allocator, a local 1,001-record
lockfile and 1,000 installed package manifests. There is no hidden lock.
The parse timer covers JSON decoding from memory after stripping the
BOM. The harness checks CRLF, ordering and a byte-identical round trip.
The load timers cover Arborist's actual-tree scan and public lock handling.
The reference is either absent, an exact match or stale after a same-size
source URL and integrity edit. Each load checks every dependency version,
source and integrity and verifies that the lock bytes did not change.

After one warmup, nine rounds rotate the three load modes so each runs
first three times. Each column reports a separate median in milliseconds.
Peak RSS covers the entire process, including fixture creation and checks.
The measurements exclude registry activity, process startup and initial
reference construction from the timers. They isolate reuse within an
invocation and do not measure persistence across invocations.

Both Linux x86-64 jobs used Rust 1.100.1 with four visible CPUs.
[Run A on 259dee6e](https://github.com/mkusaka/modpkg/actions/runs/52294291716/job/161725194532)
used an AMD EPYC 7763.
[Run B on 088792df](https://github.com/mkusaka/modpkg/actions/runs/52294623464/job/161726302107)
used an AMD EPYC 9V74. Both jobs checked the same v2 and v3 inputs at
505,225 and 274,199 bytes respectively.

| Run | Lock | JSON ms | Fresh ms | Reuse ms | Stale ms | Peak KiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| A | v2 | 1.382 | 19.194 | 17.536 | 19.234 | 16,948 |
| A | v3 | 0.803 | 18.674 | 17.648 | 19.221 | 13,576 |
| B | v2 | 1.152 | 15.788 | 14.340 | 15.737 | 16,948 |
| B | v3 | 0.655 | 15.216 | 14.514 | 15.197 | 13,456 |

A matching reference was faster than a fresh load in 35 of the 36
rounds. Median within-round savings were 1.671 and 1.429 ms for v2,
and 0.988 and 0.856 ms for v3. A stale reference must still validate the
current bytes and parse the replacement. These timings include local
filesystem reads on a warm host.

#### Borrowed lock rendering

```sh
cargo run --release --locked -p modpkg-arborist --example inventory-alloc -- --render
cargo build --locked -p modpkg-arborist --example lock-render
node tools/lock-render.cjs target/debug/examples/lock-render "$ORACLE" "$NPM_CHECKOUT"
```

Set `ORACLE` to the npm 12.2.3 `bin/npm-cli.js` file and `NPM_CHECKOUT`
to the npm/cli checkout pinned in `tools/projects.txt`. The comparison
uses npm's bundled `json-stringify-nice` with Arborist's key order.
At 7acc3775, both parsers rejected the conflict and malformed inputs.
The other 94 tracked locks and two extra cases for JavaScript property
indices and Unicode collation matched byte for byte with LF, tab-indented
CRLF and BOM-prefixed CRLF output, for 288 local comparisons.

The serializer borrows values from the candidate, sorting a temporary
list of references only for objects that need reordering. Numeric array
indices precede all other properties, as in JavaScript. Sorting is stable
for equivalent collation keys. No-op snapshot saves bypass serialization.

Three Linux x86-64 development runs per implementation with Rust 1.101.0
gave the same allocation counts on a 1,001-record lock. The probe changes
one version and checks output bytes for both reversed and previously sorted
inputs. Generic rendering includes decoding the original lock. Snapshot
measurements exclude preparing the candidate and reference.

| Lock | Changed input | Allocations before → after | Requested bytes before → after |
| --- | --- | ---: | ---: |
| v2 | Generic | 24,092 → 12,058 | 4,667,972 → 2,412,143 |
| v2 | Snapshot | 20 → 8 | 1,241,362 → 391,918 |
| v2 | Sorted snapshot | 20 → 2 | 1,241,362 → 295,886 |
| v3 | Generic | 14,073 → 7,044 | 2,869,564 → 1,484,101 |
| v3 | Snapshot | 16 → 6 | 822,882 → 256,086 |
| v3 | Sorted snapshot | 16 → 2 | 822,882 → 192,054 |

All snapshot runs had zero reallocations. Both versions still requested
zero bytes for unchanged snapshots. The counters measure heap requests
and exclude allocator overhead.

#### Public lock validation allocations

```sh
cargo run --release --locked -p modpkg-arborist --example inventory-alloc -- --actual
```

The actual-tree reader checks a matching-length v2 or later public lock
against the invocation's reference in 32 KiB chunks. Only an exact match
through EOF can reuse the parsed table. On a mismatch, the reader copies
the already verified prefix and reads the remaining bytes from the same
open file. A different length or a v1 input takes the ordinary parse path.

The allocation probe installs 1,000 local package manifests with a v3
public lock and no hidden lock. It checks every version, URL and integrity.
Both stale cases keep the original file length. The last-package edit
preserves at least 90% of the original bytes as a common prefix.

Three runs per build on Linux x86-64 used Rust 1.101.0 development builds
of the same Arborist sources with and without the reader change. Each run
returned the same counters. Values are total heap bytes requested during
the load, excluding the stack buffer and the initial reference.

| Input | Full read | Chunked validation |
| --- | ---: | ---: |
| Fresh | 4,841,454 | 4,841,286 |
| Exact match | 3,888,595 | 3,686,576 |
| Early edit | 4,841,454 | 4,841,286 |
| Last-package edit | 4,841,454 | 4,841,286 |

The matching case saved 202,019 requested bytes, including the 168 bytes
saved in every case by building the public path once. Each tree retained
2,188,635 bytes. These counters do not measure wall time or peak RSS.

#### Installed lock cache validation

```sh
cargo run --release --locked -p modpkg-arborist --example inventory-alloc -- --hidden
```

The existing npm cache at `node_modules/.package-lock.json` survives
between invocations. When the top-level node_modules directory is
strictly newer than the hidden file, loadActual skips reading that
stale file. Direct validation still reports parse errors first. On a
possible hit Arborist reads the file, rechecks the root and checks the
observed inventory, package identities, provenance, links, store slots
and directory modification times. The freshness pass borrows relative
paths from that inventory and reuses one absolute path buffer. No path
from an unverified lock entry is used to select a directory to inspect.

In the Linux development probe, compare
[5e210c03](https://github.com/mkusaka/modpkg/actions/runs/52524808052/job/162503068504)
with [33f5f455](https://github.com/mkusaka/modpkg/actions/runs/52525855214/job/162506684257).
Early rejection reduced requested heap bytes for the stale actual tree
from 4,622,874 to 3,398,791 and allocations from 32,126 to 23,100.
Retained bytes stayed at 2,188,635. The valid cache requested 4,622,844
bytes in both runs. This comparison does not measure startup time.

The probe installs 1,000 manifests. One hidden integrity differs from
the public record. A fresh cache must supply that value. After the
hidden file is backdated, the public value must win. Both files must
keep their original bytes. Three Linux x86-64 Ohm debug runs per build
gave the following total requested heap bytes with the same temporary
directory prefix. Path length affects the absolute counts.

| Operation | Owned paths | Borrowed paths |
| --- | ---: | ---: |
| Hidden validation alone | 1,494,124 | 1,224,388 |
| Actual tree with valid cache | 5,194,517 | 4,924,781 |
| Actual tree with stale cache | 5,194,673 | 4,924,937 |

Validation alone went from 11,028 to 9,028 allocations and from 1,011
to 11 reallocations. Each case retained the same number of bytes as its
baseline. These measurements cover heap traffic only.

[Linux development replay on 99b06194](https://github.com/mkusaka/modpkg/actions/runs/52409305635/job/162117346917)
measured the membership check separately on a complete 1,000-package
inventory. The median per pass was 789,290 ns with three probes per
package and 266,326 ns with one lookup. The order alternated over eight
pairs of 32 passes. Both fresh and stale cache checks passed. These
timings exclude parsing, filesystem operations and metadata validation.
Run the command above with output redirected to `hidden.jsonl` and use
`python3 tools/check-perf-probes.py hidden hidden.jsonl` to check the
samples and compute release medians separately.

[Linux release replay on 96b9b478](https://github.com/mkusaka/modpkg/actions/runs/52409731172/job/162120226545)
used the same paired procedure. Median membership time fell from
100,888 ns to 37,849 ns per 1,000 packages (62.5%). Both cache freshness
controls passed. This comparison measures only the lookup loop.

Parsed public locks remain invocation-local. A digest of the public
bytes stored alongside a second writable representation would not
establish that this representation decodes to the same metadata.
The v1 loader also hydrates the root manifest and live link targets.
The public parse timings above exclude independent validation of any
such representation.

### Retained hoist location comparisons

Run the two expressions used to check top-level locations in isolation.

```sh
cargo run --locked -p modpkg-arborist --example inventory-alloc -- --retained-locations >locations.jsonl
python3 tools/check-perf-probes.py locations locations.jsonl
```

The Linux Ohm debug build compared 10,000 prebuilt location and name
pairs, half scoped and half nested. Both expressions accepted exactly
5,000 top-level paths. Formatting a new path requested 520,000 bytes
across 10,000 allocations and 5,000 reallocations. Comparing the slice
after the exact directory prefix requested no storage. These measurements
exclude graph construction and disk access.


### Dependency flag walk: reached locations

The dependency flag walk already owns an ordered map of all inventory
locations. Track visits with bits at those stable indices, rather than
hashing every reached path again. Only visited non-root flags receive
the final dev/optional overlap adjustment. The visited words grow up to
the highest reached index, not the total number of installed packages. The work
stack stores those indices as well, avoiding another path lookup on pop.

On Linux x86-64, three paired runs of the same stable development probe
on 1,000 installed packages at the baseline and with this change produced
identical counters within each build. Counts below cover the flag walk only,
not fixture generation, loading the inventory or checking the results.

| Packages reachable from the root | Allocations before / after | Reallocations before / after | Requested bytes before / after | Retained bytes before / after |
| --- | ---: | ---: | ---: | ---: |
| All 1,000 | 13 / 4 | 9 / 10 | 152,924 / 67,000 | 50,480 / 50,480 |
| First package only | 4 / 4 | 0 / 0 | 50,580 / 50,520 | 50,480 / 50,480 |

At the intermediate revision with indexed visit bits but a path-based work
stack, the dense and sparse walks requested 83,360 and 50,528 bytes. Changing
the stack to indices saved another 16,360 and 8 bytes respectively.

Reproduce both cases with
`cargo run --locked -p modpkg-arborist --example inventory-alloc -- --walk-flags`.
Both check all five returned flags for every location. The
`sparse_visits_normalize_only_reached_packages_across_word_boundaries`
test additionally uses separated reached locations, interleaved extraneous
packages and a root with a non-default flag combination. On the pinned
npm 12.2.3 Arborist, the same expected flags held for all 1,001, 1,001
and 201 nodes respectively. These are allocation observations, not a
release install-time or cross-platform speed claim.


### Pinned real-project offline comparison with Bun

On an isolated runner, start with the same reviewed checkout and populated npm
cache used by the pinned project replay. For example:

```sh
python3 tools/bench-project.py target/release/mod /oracle/bin/npm-cli.js \
  typicode/lowdb /checkouts/lowdb /seeds/lowdb-cache --runs 3 --prime-bun /path/to/bun
```

`--prime-bun` explicitly permits **one unmeasured online install** to stage a
private Bun cache from this project's pinned registry lock; lifecycle scripts
are disabled. No existing Bun cache or user configuration is used. A separate
fresh offline warmup is followed by measured offline installs in new project
directories for npm, mod and Bun. Choose a multiple of three measured rounds
so every runner occupies every position equally. The npm reference must match
the initial Bun prime and the offline trees before any times are reported.
Bun may omit the npm private hidden lock, but no new Bun lock or changed root
inputs are accepted. Native and npm must match both locks exactly. The
result records the common installed payload digest, hidden-lock presence in
each sample and the Bun executable/version. It reports within-round paired
differences relative to npm and Bun. This compares frozen archive installs
with scripts disabled, not each manager's defaults or application test time.

### Distinguish an expanded cache from an isolated copy on Linux

For the pinned project benchmark, add `--prime-bun /path/to/bun --bun-copy-control --runs 4`
to compare npm, mod, Bun, and Bun with `--backend=copyfile`. The two Bun
modes share the same private, online-primed cache; npm and mod each receive a
separate copy of the same offline npm cache. Every timed install starts in a
fresh directory. A four-round rotation places each runner in every position.
All runners must match the same npm tree (Bun may omit only the private
lock); manifests and the public lock must match too. On Linux this control
counts regular payload files and bytes that have the same device and inode
as a regular file inside that runner's cache. It does not follow symlinks,
count the private lock, measure disk space, or include this walk in timing.

On x86_64 Linux with cache and output on tmpfs, one run of lowdb `6a6a4398`, release mod `3817b741`
(binary SHA-256 `1471d3246e4469c9724e219135270f9ef03a91b4b5446ce6247bf53896c680cc`),
npm 12.2.3, and Bun 1.5.0 produced the same payload across all 16 timed
installs (815 filesystem entries, digest
`6de113417972b89efef93f6dc58ef6b18fc6f5044522a0f43bee4079ee3d11ec`).
Every default Bun run shared all 756 regular files (71,177,910 bytes) with its
expanded cache; Bun copyfile, npm, and mod shared zero. Their elapsed medians
were 10.6, 73.1, 2623.6, and 399.1 ms respectively on a shared host; the
per-round median default-minus-copy difference was -60.2 ms. Treat these
as workload-specific controls, not a global speed ratio. Bun copyfile still
starts with expanded files, whereas the npm seed holds 10 distinct compressed
archives (24,248,622 bytes). Sharing mutable files across projects would
change isolation semantics and is not an equivalent native optimization.

A separate four-round run of the same release used mod's built-in timing
with fresh lowdb installs. The native median total was 331 ms, npm-style
`reify:unpack` 300 ms, and `reify:loadTrees` 1.5 ms. For untouched installed
trees, the median offline `install` was 29.8 ms; no unpack timer was emitted,
all 756 regular file identities were preserved, and the complete result
still matched npm in all four rounds. A dry run took 15.8 ms without writing
the tree. The phase timer includes verification, decoding, and filesystem
work; these observations do not give syscall counts or measure a full,
network-cold install, a lifecycle-enabled install, or another platform.

To reproduce the fresh-install attribution directly, pass `--phase-timing
--runs 4` to the same offline `tools/bench-project.py` command, without
`--prime-bun`. Both npm and mod receive `--timing` and an empty, private
log directory per invocation. The receipt retains named aggregate phases
from exactly one timing document per command, after the measured process
has exited. These wall timers overlap: do not sum them, interpret an absent
phase as zero, or compare instrumented numbers to ordinary timings. The
median for a phase is reported only if it was present in every measured
round for that runner. Install outputs are still compared in full.

A follow-up on this release produced eight matching offline installs:
mod's per-phase medians were 390 ms unpack, 392 ms reify, and 6 ms loadTrees;
npm's were 1200.5 ms, 1236 ms, and 9.5 ms. Whole measured command medians
were 434.6 ms and 2019.7 ms respectively. Concurrent work changed the
absolute times, but unpacking still dominated the native run. These are
fresh installations from a private warm cache, not unchanged-install times.


### Reject Linux buffering of large tar members on the pinned lowdb input

This PERF-021 follow-up tests an isolated write strategy, not a Bun substitute
or end-to-end install. With the release source `3817b741` and Rust 1.101.0,
use a small ordinary package binary to call the public
`modpkg_pacote::extract(&archive, &empty_dir)` once per archive. For this
pinned Linux x64 project, collect the regular payload locations from the
npm 12.2.3 offline install, then look up each location's SRI in the pinned
public lock. Read each of the resulting ten distinct private cache objects
and verify its SHA-512 before using it. Keep their lockfile order. Both
drivers read all archives into memory before the extraction timer starts;
process CPU includes that read. Build both with the same release profile,
single build job. The trial changes only the existing extraction condition
from `cfg!(windows) && expected > 8192` to selecting Linux as well.
No change to gzip decoding, CRC, the archive path policy, input integrity,
copy failure reporting, or shared cache behavior.

On Linux tmpfs, fix both processes to the same single logical CPU. Each
starts with a clean output directory. Drop each output only after verifying
its complete path/type/mode/content digest outside the timer and comparing
all 756 regular files by path, mode and SHA-256 to the independent npm tree.
All 26 executions (two warmups plus 12 observed pairs) agreed: 71,177,910
regular bytes, 806 unpacked entries including the ten destination roots,
tree digest `3651cf4bbdf50786fe508514e23897a8586807e3bade776c228f321a6181d84e`.
This is not the full installed-tree digest, which also records locks and
installer-created entries. Binary SHA-256s:
`94b0e18b26c601f7ffbe3aa381fb22d5d7126aaef37861fd8455205d76248671`
(direct), `1a24d8d1d8a9b5704fb6928a23315f408951b383079af3640f89ee13f1ca5c84`
(buffered). The following paired deltas are **buffered minus direct**, in ms.
The shuffled order has six pairs of each ordering.

| Pair | First | Extraction delta | Process CPU delta |
|---:|---|---:|---:|
| 1 | direct | +40.9 | +17.1 |
| 2 | direct | +46.3 | -33.6 |
| 3 | direct | -14.8 | -12.9 |
| 4 | buffered | +184.0 | +121.8 |
| 5 | buffered | -27.9 | -30.7 |
| 6 | direct | +98.8 | +97.3 |
| 7 | buffered | +116.0 | +67.8 |
| 8 | buffered | -7.1 | -8.4 |
| 9 | buffered | +215.6 | +130.2 |
| 10 | direct | +5.4 | +8.2 |
| 11 | direct | +74.7 | +169.6 |
| 12 | buffered | +15.3 | +31.4 |

The paired median is **+43.6 ms extraction**, **+24.3 ms process CPU**;
the candidate was slower in nine and eight pairs, respectively. Median
peak process RSS differed by less than one page. Shared-host wall times
vary; the output and process CPU checks are independent of the wall clock.
Keep the direct Linux writer. Do not reverse the existing Windows
decision or claim a result on physical disk, macOS, or another workload.

Two follow-up read strategies used the same independent npm comparison, 12
paired rounds per strategy, and fresh direct-baseline measurements. The
predeclared screen required the candidate to win at least nine of 12 pairs
and improve the paired median by at least 5% of the direct median for
**both** extraction wall time and process CPU. Positive deltas below mean
the candidate took longer. Each comparison passed all 26 output checks
(including warmups) against the same 756 regular-file oracle and complete
extraction-tree digest.

| Read strategy | Wall delta, ms | Wall wins | Process CPU delta, ms | CPU wins |
|---|---:|---:|---:|---:|
| 64 KiB buffer inside large tar members only | +8.19 | 6/12 | -31.52 | 8/12 |
| 64 KiB buffer between gzip decoding and tar parsing | -2.74 | 7/12 | -6.21 | 7/12 |

Neither passed. Do not select a strategy using the difference of independent
medians instead of the measured within-pair differences. In particular,
reader lookahead would also need independent error-order and gzip trailer
qualification before any change; valid archives alone cannot establish
that behavior. No shipping defaults changed.

The same 756 tar entries used borrowed paths in tar 0.4.47. An isolated
counting allocator around the second `entry.path()` lookup recorded zero
allocations and zero bytes on this input, just like converting the already
validated Unix path bytes. Removing a lookup is not evidence of savings
for this project or proof about longer, prefixed names in other archives.

### The checked-out project is not necessarily Bun-comparable

On x86_64 Linux tmpfs, `actions/checkout` at
`f548e57e544e1ff5a4c46bf1e1b8685f8e4a348a` produced 16,734 npm
snapshot entries: 14,847 files, 1,845 directories, and 42 symlinks.
The npm 12.2.3 reference included 585 installed package locations using
556 distinct verified cache objects (24,875,413 compressed bytes, all found).
The complete npm tree digest was
`92e6c2cf4bc5e338c3ff616be4a127ad8b821e05f57da7b1148840d777cdfcd2`;
public and hidden lock digests were
`4f8c64aa3807a20365c0b9c1ef4c4639549146a1ebd9ebe379e8fde1dff7938e`
and `328518b96cc461d43a5e5723a21bb5b0ebeb4cc54f0e1c9f2cb5027421d6a421`.

The optional Bun 1.5.0 online prime had **3,791 differing snapshot paths**
even after allowing the absent private lock. Differences included
`node_modules/@actions/tool-cache/node_modules/semver` and its related
bin links. The harness emitted **zero timing rows**. This is neither a
Bun-to-native speed comparison nor a claim that the application fails under
Bun. Do not quote timings for that comparison or normalize away the layout.

A separate ordinary offline comparison with npm and the optimized native
binary `1471d3246e4469c9724e219135270f9ef03a91b4b5446ce6247bf53896c680cc`
passed all eight measured installs (plus one warmup per runner). Each ran
in a fresh directory with scripts disabled and a private seeded cache;
the manifest, both locks, and the complete npm snapshot were validated.
Figures exclude cache hydration, snapshot verification, and application tests.

| Round | First | npm ms | mod ms | npm peak MiB | mod peak MiB |
|---:|---|---:|---:|---:|---:|
| 1 | npm | 9484 | 549 | 433.4 | 29.0 |
| 2 | mod | 7289 | 579 | 426.1 | 29.0 |
| 3 | npm | 7998 | 668 | 431.6 | 29.1 |
| 4 | mod | 10793 | 1659 | 425.7 | 29.1 |

Median elapsed was 8741 ms for npm and 623 ms for mod. The within-round
native-minus-npm median was -8132.5 ms and -399.8 MiB peak RSS. The shared
host had concurrent work: the variance matters, and this fixture does not
establish a general speed factor.

#### The layout changes during lock migration

On the same Linux x64 host, two separate empty caches per project ran
Bun 1.5.0 (9749a871a) with only the two pinned inputs from `bench-project.py`:
`bun install --lockfile-only --offline --ignore-scripts --cache-dir <empty>`.
The public inputs were unchanged and no `node_modules` existed after any run.
Each pair generated byte-identical Bun locks. Parse the Bun lock as JSONC;
compare its `packages` keys to the npm non-root locations (lowdb v2, checkout
v3) with each `node_modules/` path segment removed. At shared slots compare the package's
actual name, version and SHA-512 integrity, not just its installation name.

| Project | npm / Bun logical slots | Same identity at shared slots | npm-only / Bun-only slots |
| --- | ---: | ---: | ---: |
| `typicode/lowdb` at `6a6a4398` | 65 / 65 | 65 / 65 | 0 / 0 |
| `actions/checkout` at `f548e57e` | 586 / 596 | 524 / 536 | 50 / 60 |

For checkout, top-level `semver` changes from 6.3.1 to 7.8.4 and
`ansi-styles` from 4.3.0 to 5.2.0. Of 557 distinct npm package/version/SRI
identities, Bun retains 556; `brace-expansion@1.1.15` is missing. The two
Bun lock digests were `1309c2ff75afb617cbe60851662158d3380781b83f84263e84c7f4c7c2667ab5`
(lowdb) and `37356d11baf6fa25169526adb4296dd20d9fc7a7490666c4d650ec30927257e4`
(checkout). These are logical slots, including optional platforms, not counts of
installed nodes. The checkout comparison already diverges before extraction.
Explicit `--linker=hoisted` and `--linker=isolated` each generated the
same checkout lock digest. With `--frozen-lockfile --lockfile-only`, Bun
returned success but produced neither a Bun lock nor an installed tree.
Lowdb's matching inputs still require installed-tree and lock byte checks.

#### A small, eligible three-client control

A lock-only screen froze the 44 pinned project source archives then available
at or below 512 KiB. It checked only root npm v2/v3 registry-only locks with
a single SHA-512 pin per package. For 18 inputs that rule did not apply;
of 26 eligible conversions, 7 preserved every package placement and identity
and 19 did not. This bounded subset is not a prevalence estimate for all npm
projects. A matching lock is a reason to try an install, not parity evidence.

One of those matches, `11ty/eleventy-navigation` at `c0f067b6`, is now an
optional replay input. Its only pinned archive is `dependency-graph@1.0.0`
(9,333 verified bytes). On Linux x64, npm 12.2.3 and the native release from
`3817b741` produced the same 17 entries including both locks, with tree digest
`4e257c0b860014e4a23948b583e6000344e3b8ce7422959af74f069c37a203e2`.
Bun 1.5.0 matched all 13 common `node_modules` entries and preserved the
public inputs; it did not emit npm's hidden lock. A fresh Bun cache was primed
from a separate manifest and a loopback registry serving the verified archive.
npm and native used private caches offline; Bun's evaluated install also ran
offline, after the server closed. A local-file-only Bun prime was insufficient.
No elapsed-time comparison or upstream application-test result is implied.
This optional input does not change the default release profile workloads.

### Whole-gzip predecode and private handoff on lowdb (PERF-021)

A bounded package-extraction experiment on Linux used lowdb's ten independently
verified tarballs (24,248,622 compressed bytes; 71,792,128 bytes of tar).
Both arms used the same optimized native tar sanitizer/extractor
(`94b0e18b26c601f7ffbe3aa381fb22d5d7126aaef37861fd8455205d76248671`).
The baseline handed it the original gzip files. The alternative decoded each
complete gzip member, checked exact consumption and output length, then handed
that raw tar to the same extractor in a new private, RAM-backed file. It had no
persistent expanded cache and shared no mutable package files. Expected sizes
came from independent checks of these ten fixed inputs, **not** from untrusted
gzip footers. The largest output buffer was 28,036,608 bytes.

The [bounded whole-member API](https://github.com/ebiggers/libdeflate/blob/master/libdeflate.h)
was tested with the host's library (SHA-256 `1f21f19cb8406b030cdf01b598ff399e084618e53164b56c813d8c2cd6e88aca`).
Six deliberately unsupported probes (concatenation, trailing padding, truncation,
incorrect checksum, out-of-policy size and insufficient output space) did not
enter this path. This is not a replacement for npm's error and concatenated
gzip handling. The experiment did not alter a product dependency or default.

Both warmups and all 24 measured runs matched the complete expected 806-entry
extraction snapshot (756 regular files, 71,177,910 file bytes, modes included).
In twelve prebalanced single-CPU pairs on the shared host:

| Measurement | Direct median | Predecode median | Median within-pair difference |
| --- | ---: | ---: | ---: |
| Tar-extractor interval | 254.3 ms | 114.7 ms | -125.3 ms |
| End-to-end elapsed | 292.6 ms | 415.1 ms | +160.3 ms |
| Combined user and system CPU | 292.5 ms | 415.0 ms | +160.2 ms |
| Largest individual process RSS | 25,010 KiB | 71,354 KiB | +46,368 KiB |

The isolated extractor interval improved in eleven pairs, but total time and CPU
improved in only four (predeclared minimum nine, plus a five-percent improvement).
Peak individual-process RSS does not include the extra private tmpfs storage.
Do not adopt this predecode-and-handoff strategy: the shorter inner interval
excludes the work moved ahead of it. This does not measure an in-process decoder,
a full CLI install, a Bun comparison, or cross-platform performance.
