# Semver predicate benchmarks

Run from the repository root with the same Rust compiler for both commands.
Use the project's Ohm toolchain on PATH for routine measurements. The examples
use only the standard library and modpkg-node-semver. They have separate
binaries so allocation counters never instrument the timed process.

```sh
set -eu
git rev-parse HEAD
report=$(mktemp -d)
echo "Reports in $report"
rustc -Vv
cargo -V
cargo run --locked --release -p modpkg-node-semver --example semver-time > "$report/time.jsonl"
cargo run --locked --release -p modpkg-node-semver --example semver-alloc > "$report/alloc.jsonl"
python3 - "$report" <<'PY'
import json
import sys
from pathlib import Path
from statistics import median
from collections import defaultdict

data = defaultdict(list)
for path, rounds in [('time.jsonl', 8), ('alloc.jsonl', 2)]:
    with (Path(sys.argv[1]) / path).open() as f:
        rows = [json.loads(line) for line in f]
    assert len(rows) == 10 * rounds
    for row in rows:
        key = row['case'], row['method']
        for metric in ['ns_per_check', 'allocations', 'reallocations', 'requested_bytes']:
            if metric in row:
                value = row[metric]
                if metric != 'ns_per_check':
                    value /= row['checks']
                data[key + (metric,)].append(value)
for key, values in sorted(data.items()):
    print(*key[:2], key[2].removesuffix('_per_check'), 'per check, median', median(values))
PY
```

Each sample runs 65,536 checks, following an untimed warm-up. The two methods
alternate order across rounds. Both parse the candidate version on every
check. The control constructs a Range and tests it. The predicate calls
satisfies_with. Both share the current thread-local bounded comparator
cache. This is a same-revision API comparison. It cannot isolate improvements
shared by both paths, or predict end-to-end installation times.

The stable caret and two-comparator cases exercise repeated hits. Rotating
specifications vary the most recent key. The prerelease case includes
identifier allocations and the union exercises the full range constructor
in both methods. The drivers verify each version/spec pair and the per-batch
match count, checked separately using node-semver 7.8.6. Discard results on
any nonzero exit. No timing or allocation threshold determines correctness.

The allocation example forwards to the system allocator and counts Rust
allocation requests, including zeroed allocations. Reallocations are
counted separately. Requested bytes include the full requested new size of
reallocations. These process-wide counts cover only the single-threaded
batch and exclude warm-up and output. They do not measure RSS, retained
memory, or allocator overhead. Compiler optimizations may elide allocations.
For comparisons use an idle machine, identical build flags and no NODE_DEBUG.

## First release measurement

[Run 52175645108](https://github.com/mkusaka/modpkg/actions/runs/52175645108)
on bf6de14 measured the constructor and predicate in the same binary.
Medians below are nanoseconds per check over eight rounds. Allocations
are per 65,536 checks in a separate process (two rounds). Both runners
reported identical allocation counts and match totals for each input.

| Input | Linux constructor / predicate | Windows constructor / predicate | Allocations constructor / predicate |
| --- | ---: | ---: | ---: |
| Caret | 110.66 / 65.34 | 188.25 / 81.12 | 131072 / 0 |
| Comparators | 114.00 / 74.23 | 193.55 / 94.73 | 131072 / 0 |
| Rotating | 186.50 / 125.40 | 284.34 / 174.92 | 196608 / 65536 |
| Prerelease | 154.32 / 106.22 | 293.66 / 189.41 | 245760 / 114688 |
| Union | 288.92 / 284.56 | 467.00 / 458.23 | 262144 / 262144 |

Union evaluation still delegated to Range construction in this run.
Use it as a baseline for the subsequent streaming predicate. Time
differences across hosts are not a measure of OS overhead.

[Linux x64 run 52176533556](https://github.com/mkusaka/modpkg/actions/runs/52176533556)
on 11fd301 compared both paths again with streaming union evaluation.
For the union workload, constructing a Range took 297.55 ns per check
and 262,144 allocations per batch. The predicate took 254.44 ns per check
and 131,072 allocations per batch. Both matched 24,576 of 65,536 checks.
The Windows x64 job in the same run measured 363.76 and 293.86 ns
respectively, with the same allocation and match counts.
