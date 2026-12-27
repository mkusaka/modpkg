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
