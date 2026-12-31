"""Synthetic checks for PERF-021 JSONL evidence."""
import json
from pathlib import Path
import runpy
import unittest
from contextlib import redirect_stdout
from io import StringIO
import os
import sys
import tempfile
from unittest.mock import patch


release = runpy.run_path(str(Path(__file__).with_name("bench-release.py")))
validate = release["validate"]


def lines(trace=False, comparisons=()):
    result = []
    labels = ("mod", "mod-serial", *comparisons)
    for position, cli in enumerate(labels):
        for warm in (True, False):
            row = dict(cli=cli, warm=warm, packages=12, unique=3, extra_files=4,
                       file_bytes=4096, requests=[0 if warm else 3] * 3)
            if trace:
                samples = []
                for opened, stats, access in [(7, 1, 5), (1, 3, 1), (10, 6, 1)]:
                    counts = {"openat": {"calls": opened, "errors": 0},
                              "statx": {"calls": stats, "errors": 1},
                              "access": {"calls": access, "errors": 0}}
                    samples.append(dict(calls=opened + stats + access, errors=1, syscalls=counts))
                row.update(trace="%file", platform="linux", runs=3, samples=samples,
                           median_calls=13, median_errors=1,
                           median_metadata_calls=6, median_metadata_errors=1)
            else:
                row.update(origins=1, tls=False, keep_alive=False, delay_ms=0,
                           requests_per_origin=[[n] for n in row["requests"]],
                           connections=[0 if warm else 3] * 3,
                           connections_per_origin=[[0 if warm else 3] for _ in range(3)],
                           position_in_round=[(position - i) % len(labels) for i in range(3)],
                           resources=[{"max_rss_bytes": 1024}] * 3, samples_ms=[7, 8, 6],
                           median_ms=7, archive_corpus_sha256="a" * 64, payload_tree_sha256="d" * 64)
            result.append(json.dumps(row))
    return result


class ReleaseEvidence(unittest.TestCase):
    def test_four_groups_for_each_tool(self):
        for trace in (False, True):
            data = lines(trace)
            self.assertEqual(validate("\n".join(data), 3, trace), list(map(json.loads, data)))

    def test_missing_or_duplicate_group(self):
        data = lines()
        for invalid in (data[1:], data[1:] + [data[-1]]):
            with self.assertRaises(ValueError):
                validate("\n".join(invalid), 3, False)

    def test_bad_counts_and_incomplete_samples(self):
        for trace, key in [(False, "requests"), (False, "samples_ms"),
                           (False, "resources"), (True, "samples")]:
            data = lines(trace)
            row = json.loads(data[0])
            row[key] = [1, 0, 0] if key == "requests" else row[key][1:]
            data[0] = json.dumps(row)
            with self.assertRaises(ValueError):
                validate("\n".join(data), 3, trace)

    def test_fixture_drift_and_nonrepresentative_samples(self):
        for trace in (False, True):
            data = lines(trace)
            data[-1] = json.dumps(dict(json.loads(data[-1]), unique=4))
            with self.assertRaisesRegex(ValueError, "fixture"):
                validate("\n".join(data), 3, trace)
        for key, invalid in [
            ("archive_corpus_sha256", ["b" * 64, None, "", "g" * 64]),
            ("payload_tree_sha256", ["b" * 64, None, "", "g" * 64]),
            ("median_ms", [None, 8, float("nan")]),
            ("samples_ms", [[6, 7, v] for v in (False, 0, -1, "8", float("inf"), float("nan"))]),
            ("resources", [[v] * 3 for v in (None, {}, {"max_rss_bytes": True},
                                              {"max_rss_bytes": 0}, {"max_rss_bytes": -1})]),
        ]:
            for value in invalid:
                with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                    data = lines(comparisons=["npm"])
                    data[-1] = json.dumps({**json.loads(data[-1]), key: value})
                    validate("\n".join(data), 3, False, ["npm"])

    def test_rejects_unmatched_transports_and_network_activity_without_a_get(self):
        for patch in ({"origins": True}, {"tls": True}, {"keep_alive": True}, {"delay_ms": 1},
                      {"connections": [1, 0, 0], "connections_per_origin": [[1], [0], [0]]},
                      {"connections_per_origin": [[0], [], [0]]}, {"requests_per_origin": [[0], [1], [0]]},
                      {"connections": [False, 0, 0]}, {"requests_per_origin": [[0], [0]]}):
            with self.subTest(patch=patch), self.assertRaisesRegex(ValueError, "registry|loopback|per-trial"):
                data = lines()
                data[0] = json.dumps({**json.loads(data[0]), **patch})
                validate("\n".join(data), 3, False)
        data = lines()
        data[1] = json.dumps({**json.loads(data[1]), "connections": [0, 3, 3],
                              "connections_per_origin": [[0], [3], [3]]})
        with self.assertRaisesRegex(ValueError, "connections"):
            validate("\n".join(data), 3, False)

    def test_untraced_order_requires_real_round_robin_positions(self):
        data = lines(comparisons=["npm", "bun"])
        for replacement in ([0, 0, 0], [1, 0, 3], [True, 3, 2], [4, 3, 2], [0, 3]):
            with self.subTest(replacement=replacement), self.assertRaisesRegex(ValueError, "positions"):
                rows = list(data)
                rows[0] = json.dumps({**json.loads(rows[0]), "position_in_round": replacement})
                validate("\n".join(rows), 3, False, ["npm", "bun"])
        for i in (2, 3):
            data[i] = json.dumps({**json.loads(data[i]), "position_in_round": [0, 3, 2]})
        with self.assertRaisesRegex(ValueError, "overlap"):
            validate("\n".join(data), 3, False, ["npm", "bun"])

    def test_inconsistent_syscall_reports(self):
        for key, invalid in [("platform", "darwin"), ("runs", 7), ("trace", "all"),
                             ("samples_ms", [1, 2, 3]), ("median_ms", 2), ("resources", []),
                             ("median_calls", 12), ("median_errors", True),
                             ("median_metadata_calls", 13), ("median_metadata_errors", 0)]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                data = lines(True)
                data[-1] = json.dumps({**json.loads(data[-1]), key: invalid})
                validate("\n".join(data), 3, True)

    def test_syscall_samples_must_reconcile_even_off_the_median(self):
        for change in [{"syscalls": {}}, {"calls": 20}, {"errors": True}, {"errors": 0},
                       {"syscalls": {"statx": {"calls": 17, "errors": True}}},
                       {"syscalls": {"statx": {"calls": 0, "errors": 1},
                                     "openat": {"calls": 17, "errors": 0}}}]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                data = lines(True)
                row = json.loads(data[0])
                row["samples"][2].update(change)
                data[0] = json.dumps(row)
                validate("\n".join(data), 3, True)

    def test_comparison_alias_requests(self):
        for label in ("baseline", "npm", "bun"):
            data = lines(False, [label])
            cold = json.loads(data[-1])
            cold["requests"] = [12, 5, 3]
            cold["requests_per_origin"] = [[12], [5], [3]]
            data[-1] = json.dumps(cold)
            validate("\n".join(data), 3, False, [label])
            with self.assertRaises(ValueError):
                validate("\n".join(data[:-1]), 3, False, [label])
            warm = json.loads(data[-2])
            warm["requests"] = [1, 0, 0]
            data[-2] = json.dumps(warm)
            with self.assertRaises(ValueError):
                validate("\n".join(data), 3, False, [label])

    def test_oracle_and_baseline_digests_and_trace_labels(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            candidate = root / "candidate"
            baseline = root / "previous"
            oracle = root / "bin/npm-cli.js"
            oracle.parent.mkdir()
            bun = root / "bun"
            for path in (candidate, baseline, oracle, bun):
                path.write_text(path.name)
            manifest = root / "package.json"
            manifest.write_text('{"name":"npm","version":"11.0.0"}')
            with self.assertRaises(ValueError):
                release["npm_cli"](oracle)
            manifest.write_text('{"name":"npm","version":"12.2.3"}')
            lookalike = root / "other/npm-cli.js"
            lookalike.parent.mkdir()
            lookalike.write_text("not the entry script")
            with self.assertRaises(ValueError):
                release["npm_cli"](lookalike)
            argv = ["bench-release.py", str(candidate), "--baseline", str(baseline),
                    "--oracle", str(oracle), "--bun", str(bun), "--trace"]
            output = StringIO()
            replies = ["v24.24.0", "1.5.0", "\n".join(lines(False, ["npm", "baseline", "bun"])),
                       "\n".join(lines(True)), "\n".join(lines(True))]
            with patch.object(sys, "argv", argv), patch.dict(os.environ, GITHUB_STEP_SUMMARY=""), \
                    patch.dict(release["main"].__globals__, trace_status=lambda _: "enabled"), \
                    patch("subprocess.check_output", side_effect=replies) as run, redirect_stdout(output):
                release["main"]()
            self.assertEqual(run.call_args_list[2].args[0][2:8],
                             [str(candidate), str(oracle), "--baseline", str(baseline), "--bun", str(bun)])
            self.assertEqual(run.call_args_list[-1].args[0][2], str(baseline))
            records = [json.loads(row) for row in output.getvalue().splitlines()]
            self.assertEqual(len(records), 18)
            self.assertTrue(all(row["bun"] == "1.5.0" for row in records))
            self.assertFalse(any(row["tool"] == "bench-syscalls.py" and row["measurement"]["cli"] == "bun"
                                 for row in records))
            paths = {"mod": candidate, "baseline": baseline, "npm": oracle, "bun": bun}
            for row in records:
                label = row["measurement"]["cli"].removesuffix("-serial")
                self.assertEqual(row["sha256"], release["sha256"](paths[label]))
            self.assertEqual(records[-1]["measurement"]["cli"], "baseline-serial")


if __name__ == "__main__":
    unittest.main()
