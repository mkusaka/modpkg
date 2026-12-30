"""Regression checks for the incremental and allocation reporting gates."""
from copy import deepcopy
from pathlib import Path
import runpy
import tempfile
import unittest


probe = runpy.run_path(str(Path(__file__).with_name("check-perf-probes.py")))


class Reports(unittest.TestCase):
    def test_replacing_a_directory_can_preserve_each_file(self):
        bench = runpy.run_path(str(Path(__file__).with_name("bench-incremental.py")))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            retained = ["stable", "@scope/leaf"]
            for name in retained:
                package = root / "node_modules" / name
                package.mkdir(parents=True)
                (package / "package.json").write_text("{}")
                (package / "asset.bin").write_bytes(b"payload")
            for path in ("package-lock.json", "node_modules/.package-lock.json"):
                (root / path).write_text("{}")
            original = bench["directory_ids"](root, retained)
            files = bench["observed"](root, retained, "asset.bin")
            state = bench["retained_state"]
            initial = state(root, retained, "asset.bin")
            locked = state(root, retained, "asset.bin", locks=True)
            leaf = root / "node_modules/@scope/leaf"
            saved = root / "saved"
            leaf.rename(saved)
            leaf.mkdir()
            for path in saved.iterdir():
                path.rename(leaf / path.name)
            self.assertEqual(files, bench["observed"](root, retained, "asset.bin"))
            self.assertNotEqual(initial, state(root, retained, "asset.bin"))
            self.assertNotEqual(locked, state(root, retained, "asset.bin", locks=True))
            unchanged = state(root, retained, "asset.bin")
            prior = state(root, retained, "asset.bin", locks=True)
            (root / "node_modules/.package-lock.json").write_text('{"changed": true}')
            self.assertEqual(unchanged, state(root, retained, "asset.bin"))
            self.assertNotEqual(prior, state(root, retained, "asset.bin", locks=True))
            current = bench["directory_ids"](root, retained)
            self.assertEqual(original[0], current[0])
            self.assertNotEqual(original[1], current[1])

    def test_hidden_cache_checks_paired_samples_and_stale_control(self):
        rows = [dict(case=name, nodes=1001) for name in
                ("actual_hidden", "hidden_validation", "actual_hidden_stale")]
        pair = dict(case="hidden_membership", packages=1000, passes_per_sample=32,
                    original_ns=[320] * 8, single_lookup_ns=[32, 64] * 4)
        check = probe["hidden"]
        self.assertEqual(check(rows + [pair]), {"original_ns": 10, "single_lookup_ns": 1.5})
        for invalid in (rows, rows[:-1] + [pair], rows + [pair, pair]):
            self.assertRaises(ValueError, check, invalid)
        for change in (dict(packages=999), dict(passes_per_sample=16), dict(original_ns=[32] * 7),
                       dict(single_lookup_ns=[0] * 8), dict(original_ns=[True] * 8)):
            self.assertRaises(ValueError, check, rows + [dict(pair, **change)])

    def test_location_counts_and_allocation_control(self):
        borrowed = dict(case="borrowed-location", nodes=10000, distinct_names=10000,
                        allocations=0, reallocations=0, requested_bytes=0, retained_bytes=0)
        formatted = dict(borrowed, case="formatted-location", allocations=10000, requested_bytes=260000)
        probe["locations"]([formatted, borrowed])
        for rows in ([formatted], [borrowed, borrowed], [dict(formatted, allocations=0), borrowed],
                     [formatted, dict(borrowed, nodes=5000)], [formatted, dict(borrowed, allocations=1)],
                     [formatted, dict(borrowed, requested_bytes=False)]):
            with self.assertRaises(ValueError):
                probe["locations"](rows)

    def test_incremental_requires_each_trial_and_control(self):
        rows = []
        for phase in ("unchanged", "version", "omit-one", "restore-one",
                      "alias-omit-one", "alias-restore-one", "shared-omit-one", "shared-restore-one",
                      "hoisted-omit-one", "hoisted-restore-one",
                      "2-leaves-hoisted-omit-one", "2-leaves-hoisted-restore-one",
                      "cycle-hoisted-omit-one", "cycle-hoisted-restore-one"):
            control = "mod-restage" if phase.startswith(("alias-", "shared-", "hoisted-", "2-leaves-hoisted-", "cycle-hoisted-")) else "mod-serial"
            for cli in ("npm", "mod", control):
                replaced = 8 if cli == "mod-restage" else 0
                sample = dict(replaced_directories=replaced // 2, changed_files=replaced, changed_bytes=replaced * 12,
                              public_lock_replaced=0, hidden_lock_replaced=1,
                              elapsed_ms=10, max_rss_bytes=4096, user_ms=2, system_ms=1,
                              block_inputs=0, block_outputs=0)
                rows.append(dict(phase=phase, cli=cli, runs=3, retained_files=8, connections=0,
                                 median=sample, samples=[dict(sample) for _ in range(3)]))
        check = probe["incremental"]
        chain = [dict(row, phase="2-chain-" + row["phase"]) for row in rows
                 if row["phase"].startswith("hoisted-")]
        parents = [dict(row, phase="dev-parent-" + row["phase"]) for row in rows
                   if row["phase"].startswith("shared-")]
        nested = [dict(row, phase=row["phase"].replace("-shared-", "-nested-")) for row in parents]
        batch = [dict(row, phase=row["phase"].replace("-nested-", "-batch-").replace("-one", "-two"))
                 for row in nested]
        mixed = [dict(row, phase=row["phase"].replace("-batch-", "-mixed-")) for row in batch]
        combined = [dict(row, phase=row["phase"].replace("-mixed-", "-combined-")) for row in mixed]
        complete = parents + nested + batch + mixed + combined
        check(complete, 3, 4, dev_parent=True)
        # Reject the earlier full-restage samples in either direction.
        for phase in ("dev-parent-nested-omit-one", "dev-parent-nested-restore-one",
                      "dev-parent-batch-omit-two", "dev-parent-batch-restore-two",
                      "dev-parent-mixed-omit-two", "dev-parent-mixed-restore-two",
                      "dev-parent-combined-omit-two", "dev-parent-combined-restore-two"):
            baseline = next(row for row in complete if row["cli"] == "mod-restage" and row["phase"] == phase)
            old = [dict(baseline, cli="mod") if (row["cli"], row["phase"]) == ("mod", phase) else row
                   for row in complete]
            self.assertRaises(ValueError, check, old, 3, 4, dev_parent=True)
        for bad in (parents, nested, parents + nested, complete[:-1], chain, complete + complete):
            self.assertRaises(ValueError, check, bad, 3, 4, dev_parent=True)
        check(chain, 3, 2, 2)
        for subset, depth in [(chain, 1), (chain, 3), (chain[:-1], 2), (chain + chain, 2)]:
            self.assertRaises(ValueError, check, subset, 3, 2, depth)
        self.assertRaises(ValueError, check, chain, 3, 5, 2)
        check(rows, 3, 4)
        for bad in (rows[:-1], rows + rows[-1:], rows[:-1] + rows[:1]):
            self.assertRaises(ValueError, check, bad, 3, 4)
        self.assertRaises(ValueError, check, rows, 1, 4)
        self.assertRaises(ValueError, check, rows, 3, 24)
        for key, value in [("replaced_directories", 0), ("replaced_directories", 4.0),
                           ("changed_bytes", 0), ("hidden_lock_replaced", 2),
                           ("elapsed_ms", float("nan")), ("max_rss_bytes", 0),
                           ("user_ms", -1), ("block_outputs", None)]:
            with self.subTest(key=key):
                bad = deepcopy(rows)
                bad[-1]["samples"][0][key] = value
                self.assertRaises(ValueError, check, bad, 3, 4)
        rows[0]["samples"][0]["elapsed_ms"] = 99
        check(rows, 3, 4)
        rows[0]["median"]["elapsed_ms"] = 99
        self.assertRaises(ValueError, check, rows, 3, 4)
        rows[0]["median"]["elapsed_ms"] = 10
        rows[-1]["samples"][0]["changed_files"] = 0
        self.assertRaises(ValueError, check, rows, 3, 4)

    def test_lock_reuse_requires_late_invalidation_and_an_allocation_saving(self):
        rows = [dict(case="actual_" + case, allocations=10, requested_bytes=100, nodes=4)
                for case in ("fresh", "reuse", "stale", "late_stale")]
        rows[1].update(allocations=9, requested_bytes=90)
        check = probe["actual"]
        check(rows)
        self.assertRaises(ValueError, check, rows[:-1])
        self.assertRaises(ValueError, check, rows + rows[:1])
        rows[1]["allocations"] = 10
        self.assertRaises(ValueError, check, rows)


if __name__ == "__main__":
    unittest.main()
