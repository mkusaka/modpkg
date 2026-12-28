"""Contract checks for the isolated Linux CPU benchmark."""
import os
from pathlib import Path
import runpy
import unittest
from unittest.mock import patch

driver = runpy.run_path(str(Path(__file__).with_name("bench-cpu.py")))


def fixture():
    return [dict(cli=label, warm=warm, packages=16, unique=16, extra_files=4,
                 file_bytes=262144, samples_ms=[6, 4, 5], requests=[0 if warm else 16] * 3,
                 delay_ms=20, delay_every=1,
                 peak_pending=[0 if warm else min(driver["LIMITS"].get(label, 1), 16)] * 3,
                 connections=[0 if warm else 16] * 3,
                 resources=[dict(user_ms=2, system_ms=1, max_rss_bytes=512)] * 3)
            for label in sorted(driver["LABELS"]) for warm in (False, True)]


class CpuProfile(unittest.TestCase):
    def test_masks_respect_sparse_cpu_sets(self):
        self.assertEqual(driver["masks"]({11, 2, 6}), ({2}, {2, 6}))
        with self.assertRaises(RuntimeError):
            driver["masks"]({2})

    def test_driver_restores_affinity_even_on_failure(self):
        state = {2, 4}

        def set_mask(pid, mask):
            self.assertEqual(pid, 0)
            state.clear()
            state.update(mask)

        with patch.object(os, "sched_getaffinity", lambda pid: state.copy(), create=True), \
                patch.object(os, "sched_setaffinity", set_mask, create=True):
            with self.assertRaisesRegex(ValueError, "probe"):
                with driver["affinity"]({4}):
                    self.assertEqual(state, {4})
                    raise ValueError("probe")
            self.assertEqual(state, {2, 4})
            with self.assertRaises(RuntimeError):
                with driver["affinity"]({5}):
                    self.fail("widened CPU set")

    def test_complete_and_verified_results_only(self):
        rows = driver["summarize"](fixture(), {2})
        self.assertEqual(len(rows), 14)
        self.assertEqual([r["delay_ms"] for r in rows], [20, 0] * 7)
        self.assertEqual(rows[0]["median_elapsed_ms"], 5)
        self.assertEqual(rows[0]["median_cpu_ms"], 3)
        self.assertEqual(rows[0]["average_cores"], [0.5, 0.75, 0.6])
        for label, wrong in [("mod-serial", 2), ("mod-workers-2", 1), ("mod-workers-32", 15)]:
            with self.subTest(label=label), self.assertRaises(RuntimeError):
                invalid = fixture()
                record = next(r for r in invalid if r["cli"] == label and not r["warm"])
                record["peak_pending"] = [wrong] * 3
                driver["summarize"](invalid, {2})
        records = fixture()
        for invalid in (records[1:], records + records[:1]):
            with self.assertRaises(RuntimeError):
                driver["summarize"](invalid, {2})
        for field, value in [("requests", [15] * 3), ("peak_pending", [17] * 3), ("delay_ms", 0)]:
            with self.subTest(field=field), self.assertRaises(RuntimeError):
                invalid = fixture()
                invalid[0][field] = value
                driver["summarize"](invalid, {2})
        for field, value in [
            ("requests", [0, 0, 1]), ("connections", [0, 1, 0]),
            ("resources", []), ("samples_ms", [0, 1, 2]), ("unique", 1)
        ]:
            with self.subTest(field=field), self.assertRaises(RuntimeError):
                invalid = fixture()
                invalid[1][field] = value
                driver["summarize"](invalid, {2})


if __name__ == "__main__":
    unittest.main()
