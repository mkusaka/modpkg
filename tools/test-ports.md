# Reviewing upstream test ports

Use Python 3.11+, Git and Node 24. The inventory uses Node's bundled Acorn
parser through the internal module loader. This is a development-only dependency
on Node 24 internals. Run from the repository root.

```sh
python3 tools/porting.py --fetch --upstream ../upstream
python3 tools/test-ports.py --upstream ../upstream
python3 tools/test-ports.py --upstream ../upstream --json > test-inventory.json
```

The first command fetches the revisions in each crate's Cargo metadata.
The inventory reads Git blobs at the resolved commits. It does not execute
JavaScript from those checkouts. The JSON output records source paths relative
to each upstream package, revision, line, column, title or title expression,
call kind and status. Use the following command to print remaining literal
registrations for one crate.

```sh
jq -r '.files[] | select(.crate=="cli") | .file as $path |
  .records[] | select(.status=="unmapped") | [$path,.line,.name] | @tsv' test-inventory.json
```

CI uses `--check-roadmap --reports-dir "$RUNNER_TEMP/ports"` to generate
the summary and all three detail reports from one parse of the pinned
sources. The files `pending.jsonl`, `module.jsonl` and `suite.jsonl`
have the same records and ordering as the individual detail commands.

The roadmap check requires a pinned explanation and related Rust regression
for every outstanding registration, including explicit skips. It rejects
unmapped parent, module and helper calls even if the summary counts have
been updated. The diagnostic commands still list new gaps before review.
Recording a difference gives no parity credit.

## Reading the counts

Each test declaration is a **source site**. The parser recognizes bare
`test(...)` and calls through `t`, `tap` and `rhTest` with `test`, `only`,
`skip` or `todo`. Skipped and conditional registrations can appear in this
inventory. The four site categories are mutually exclusive.

- **suites** contain another recognized registration. A suite may also contain
  assertions.
- **dynamic** includes leaf declarations with computed titles, or inside
  loops, map or forEach. One site may register many cases at runtime.
- **mapped** counts literal leaf sites manually traced to Rust tests.
- **unmapped** counts the remaining literal leaf sites. A Rust test may already
  exercise that behavior without a reviewed mapping.

**no_sites** is a file count. It includes helpers, files with top-level
assertions, and files using other registration mechanisms. The file scope
comes from porting.py. Wrapper functions, aliases, assertions outside recognized
registrations and actual parameter combinations require separate review.
The counts do not establish runtime coverage or compatibility.

## Adding a mapping

Add a row to tools/test-ports.json or tools/test-ports-CRATE.json after
comparing the pinned test and its assertions to the Rust port. The five fields
are crate, JS path, one-based line, exact title and crate-relative Rust test.
For an integration test in a different crate, prefix the test path with the
target crate directory and a colon, e.g. `cli:tests/isolated_mode.rs::simple_dependency`.
The inventory counts the mapping against the original upstream crate.
One Rust test may check several upstream cases. Keep one row per upstream site.
For example, the lifecycle order fixture uses a local archive instead of a
mock registry and checks dependency presence at each script event.

```json
["cli", "test/lib/commands/ci.js", 221, "lifecycle scripts", "tests/install_lifecycle.rs::ci_lifecycle_order"]
```

The inventory rejects duplicate or stale mappings and checks for a named Rust
test function. It cannot verify the assertions, platform gates or execution
status. Run the linked Rust tests separately.

```sh
cargo nextest run -p modpkg-cli --test install_lifecycle --test rebuild --test run_defaults
cargo nextest run -p modpkg-run-script --test upstream
```

The **Upstream test inventory** workflow checks mappings on pushes to main
that touch crates, inventory tooling or the workflow. It also supports manual
runs. GitHub Actions displays the per-crate table in the job summary. Unmapped
sites remain visible and do not fail this workflow.

## Dynamic registrations

[dynamic-ports.json](dynamic-ports.json) lists reviewed concrete titles and
Rust tests for parameterized leaf sites. Each group pins the crate, path,
line, exact title expression and upstream commit. Review the entire input
matrix before adding a group. The checker validates the target functions
and rejects duplicate case identities, stale revisions and changed registrations.
The JSON report annotates those sites with their cases and reports
`dynamic_review` separately. These cases never increase the literal count.
The inventory does not execute upstream JavaScript or infer unreviewed
parameter combinations.

The SemVer comparison, equality and intersection groups share [dynamic-matrices.json](dynamic-matrices.json).
Each row records the two inputs, any expected intersection result, the Rust option bits and the exact
upstream JavaScript title. The checker compares row order, values and option
bits against the tuple arrays included by the Rust tests.
When upstream repeats the same title with different prerelease options,
the report disambiguates by input tuple. An optional `also` list names the
additional Rust tests needed to cover typed objects alongside string inputs.

The CLI change-summary snapshots share an empty TAP title. The report lists
the four counts, JSON flag and command as the case identity. The validator
checks all 162 install combinations and the two additional audit rows.

### Review queue

Run `python3 tools/test-ports.py --upstream ../upstream --pending` for
one JSON array per outstanding registration or unclassified file. Each row
lists the crate, path, line, title or expression, and category. A file with
no recognized sites has null line and title. The inventory workflow prints
these records in a separate step. Suites are reported in the summary only.
A reviewed dynamic registration is excluded from this queue even when the
same file has other unreviewed registrations.

A target such as `src/lib.rs::compile_fail:private_constructor` identifies
a named function inside a Rustdoc `compile_fail` example. The inventory
checks the function and enclosing fence. The workspace doctest job checks
the expected compilation failure. Use this for compile-time API boundaries
that cannot be observed by a runtime test.

## Diagnosing a local run split across binaries

When disk limits require separate Nextest runs, use disjoint binary
selections from the same checkout on one platform. Save each complete log
with both output streams and the default per-test status lines. For example,
after collecting the logs run

```sh
python3 tools/port-results.py --local-shards libraries.log cli.log arborist-*.log
```

Each log must have a single successful summary and a complete pass sequence.
Repeated binary and test name pairs across logs are errors. A filtered test
contributes only if another shard actually ran it. Missing targets remain
visible in the report. This command cannot verify revision identity, so
start a fresh set after changing sources or toolchains. It never supplies
a platform output for the CI matrix. Check doctests separately.
