"""Regression tests for correlating Nextest logs and pinned Rust selectors."""
from pathlib import Path
import json
import runpy
import unittest
from contextlib import redirect_stdout
from io import StringIO

module = runpy.run_path(str(Path(__file__).with_name("port-results.py")))
LOG = """
    PASS [   0.004s] ( 1/4) modpkg-cli error_report::tests::local
    PASS [   0.003s] ( 2/4) modpkg-cli::bin/mod commands::view::tests::fields
    PASS [   0.006s] ( 3/4) modpkg-arborist::graph same
    PASS [   0.008s] ( 4/4) modpkg-arborist::graph other::same
 Summary [   0.121s] 4 tests run: 4 passed, 0 skipped
"""


class PortResults(unittest.TestCase):
    def setUp(self):
        self.tests = module["results"](LOG)

    def test_separate_packages_modules_and_binaries(self):
        for selector, outcome in [
            ("src/utils/error_report.rs::local", "passed"),
            ("cli:src/commands/view.rs::fields", "passed"),
            ("src/commands/view.rs::local", "module mismatch"),
            ("tests/view.rs::fields", "unobserved"),
            ("arborist:tests/graph.rs::same", "ambiguous"),
            ("../arborist/tests/graph.rs::same", "ambiguous"),
            ("src/lib.rs::compile_fail:sample", "doctest"),
        ]:
            with self.subTest(selector=selector):
                self.assertEqual(module["status"](self.tests, "cli", selector), outcome)

    def test_same_name_in_separate_modules(self):
        tests = module["results"](LOG.replace("error_report::tests::local", "commands::prune::fields"))
        for command in ("view", "prune"):
            selector = f"src/commands/{command}.rs::fields"
            self.assertEqual(module["status"](tests, "cli", selector), "passed")
        self.assertEqual(module["status"](tests, "cli", "src/main.rs::fields"), "ambiguous")

    def test_local_shards_require_disjoint_complete_runs(self):
        combine = module["local_shards"]
        extra = LOG.replace("modpkg-cli", "modpkg-config").replace("modpkg-arborist", "modpkg-pack")
        tests = combine([LOG, extra])
        self.assertEqual(sum(map(len, tests.values())), 8)
        self.assertEqual(module["status"](tests, "cli", "src/commands/view.rs::fields"), "passed")
        for invalid in ([], [LOG, LOG], [extra, LOG.replace("4 passed", "3 passed")],
                        [LOG, extra.replace("modpkg-config", "modpkg-cli")]):
            with self.assertRaises(ValueError):
                combine(invalid)

    def test_partial_group_does_not_count(self):
        groups = [
            ("cli", [], 1),
            ("cli", ["src/commands/view.rs::fields"], 2),
            ("cli", ["src/commands/view.rs::fields", "tests/missing.rs::other"], 3),
        ]
        with redirect_stdout(StringIO()):
            self.assertEqual(module["report"](self.tests, "calls", groups), (2, 6))

    def test_matrices_require_secondary_tests_and_exclude_pending_cases(self):
        target = "src/commands/view.rs::fields"
        groups = [
            {"crate": "cli", "cases": [{"rust": target}], "expectedCases": 4},
            {"crate": "cli", "matrix": "sample", "rust": target, "reviewedCases": 5,
             "also": ["tests/nonexistent.rs::other"]},
        ]
        with redirect_stdout(StringIO()):
            cases = module["dynamic_targets"](groups)
            self.assertEqual(module["report"](self.tests, "dynamic", cases), (1, 6))

    def test_platform_union_requires_complete_groups_and_identical_ledgers(self):
        a = "src/utils/error_report.rs::local"
        b = "src/commands/view.rs::fields"
        groups = module["test_groups"]({
            "Literal": [("cli", ["src/lib.rs::compile_fail:sample"], 1), ("cli", [a], 1)],
            "Dynamic": [("cli", [a, b], 7)],
        })
        self.assertEqual(len(groups), 2)
        linux = module["results"](LOG.replace("::fields", "::second"))
        win = module["results"](LOG.replace("::local", "::first"))

        def result(tests):
            return json.dumps(module["evidence"](tests, groups))

        outputs = {"linux": result(linux), "darwin": result(linux), "win32": result(win)}
        verify = module["verify_matrix"]
        with redirect_stdout(StringIO()):
            with self.assertRaisesRegex(ValueError, "lack a complete"):
                verify(groups, outputs)
            outputs["win32"] = result(self.tests)
            verify(groups, outputs)
            with self.assertRaisesRegex(ValueError, "Different mapping"):
                verify(list(reversed(groups)), outputs)
            with self.assertRaisesRegex(ValueError, "Invalid mapping"):
                broken = json.loads(outputs["linux"])
                broken["missing"] = [len(groups)]
                verify(groups, {**outputs, "linux": json.dumps(broken)})
            with self.assertRaisesRegex(ValueError, "No Nextest evidence"):
                verify(groups, {**outputs, "darwin": ""})

    def test_standalone_and_divergent_cases_are_distinct_evidence(self):
        ledgers = module["ledgers"]()
        root = Path(__file__).parent
        files = json.loads((root / "top-level-ports.json").read_text(encoding="utf-8"))
        differences = json.loads((root / "port-differences.json").read_text(encoding="utf-8"))
        calls = [call for f in files for target in f["targets"] for call in target["calls"]]
        self.assertTrue(calls)
        groups = module["test_groups"](ledgers)
        observed = [(crate, tests, count) for kind, crate, tests, count in groups
                    if kind == "Standalone call"]
        self.assertEqual(sum(count for _, _, count in observed), len(calls))
        self.assertEqual(
            [(crate, tests) for kind, crate, tests, _ in groups
             if kind == "Known difference regression"],
            [(case["crate"], case["rust"]) for case in differences if case["kind"] == "test"])
        skips = [(case["crate"], case["rust"], 1) for case in differences if case["kind"] == "skip"]
        self.assertEqual(len(skips), 5)
        self.assertEqual(ledgers["Upstream skip regression"], skips)
        self.assertEqual([(crate, tests, count) for kind, crate, tests, count in groups
                          if kind == "Upstream skip regression"], skips)
        # A matching literal cannot stand in for an unrelated missing target.
        sample = [("Literal", "cli", ["src/utils/error_report.rs::local"], 1),
                  ("Known difference regression", "cli", ["src/main.rs::absent"], 1)]
        self.assertEqual(module["evidence"](self.tests, sample)["missing"], [1])

    def test_compile_fail_source_line(self):
        source = "/// Example\n/// ```compile_fail,E0423\n/// fn hidden() {\n/// }\n/// ```"
        self.assertEqual(module["doctest_line"](source, "hidden"), 2)
        with self.assertRaises(ValueError):
            module["doctest_line"](source.replace("compile_fail", "rust"), "hidden")

    def test_filtered_success_counts_only_observed_passes(self):
        filtered = LOG.replace("passed, 0 skipped", "passed (1 slow), 84 skipped")
        self.assertEqual(module["results"](filtered), self.tests)

    def test_fail_closed_on_partial_logs(self):
        for text in ("", LOG.replace("4 passed", "3 passed"), LOG.replace("PASS", "SKIP", 1),
                     LOG.replace(" 3/4", " 2/4"), LOG.replace(" 3/4", " 3/5"),
                     LOG.replace("other::same", "same"), LOG + LOG.splitlines()[-1],
                     LOG + " Summary [ 1s] 1 test run: 1 failed",
                     LOG.replace("0 skipped", "1 failed"),
                     LOG + " Summary [ 1s] 2 tests run: 1 passed, 1 failed"):
            with self.assertRaises(ValueError):
                module["results"](text)


if __name__ == "__main__":
    unittest.main()
