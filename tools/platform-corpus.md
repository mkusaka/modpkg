# Platform installation comparison

Use **Actions → Platform installation comparison → Run workflow** to run the
Windows or macOS replay, or choose both. Changes on main to the workflow,
platform harness or tree comparator trigger both systems. The separate Linux workflow still
covers all 87 projects. A platform result covers only the projects and modes
listed in that job's summary.

## Scope

The harness reads [projects.txt](projects.txt) directly. It rejects missing,
duplicate or malformed pins. The initial selection includes a small package
(lowdb), a GitHub Action (checkout) and a larger development toolchain
(jQuery). Their pinned locks use the npm registry, declare executable bins
and have no workspace link records. This replay does not cover junctions,
workspace links or lifecycle hooks.

The runner uses Node 24.24.0 and npm 12.2.3. It downloads pinned source
archives and registry packages. CI uses `--jobs 2` to compare up to two projects at once.
Each project shares its own archive and package cache across three
sequential modes. Rows remain in pin order. Local runs default to one
worker and a shared cache. Both clients use `--prefer-offline`,
`--no-fund`, `--no-audit` and `--ignore-scripts`. Do not interpret this as a
fully offline cache test. Each project runs in fresh directories for:

- `ci`
- `install`
- `ci --omit=dev`

Every comparison uses [tree-parity.py](tree-parity.py) unchanged. It checks
the root package manifest, public lock and every installed entry, including
the hidden lock, bin shims, empty directories, platform-reported modes and
literal symlink targets. There are no line-ending conversions or filename
exclusions. Compare npm with mod on the same OS. Windows shims and POSIX
links produce different tree digests across platforms.

## Local replay

Use Python 3.12 or newer, curl, Node and an existing pinned npm CLI checkout.
Build the native CLI with the project's normal development build first.

```sh
python3 tools/test-platform-corpus.py
python3 tools/platform-corpus.py target/debug/mod /path/to/npm/bin/npm-cli.js
```

Use `target/debug/mod.exe` on Windows. The script prints JSONL records with
the revision, mode and tree and lock hashes. A comparison failure produces
an error record and the remaining cases run. Any error yields a nonzero
exit. The workflow copies these same records to its job summary.
