"""Regressions for project outputs not covered by the node_modules snapshot."""
from pathlib import Path
import runpy
import tempfile
import unittest

parity = runpy.run_path(str(Path(__file__).with_name("project-parity.py")))


class LifecycleOutputTests(unittest.TestCase):
    def test_checkout_requires_exact_suites_and_total(self):
        suites = parity["CHECKOUT_SUITES"]
        self.assertEqual(len(suites), 10)
        root = Path.cwd()
        rows = [{"name": str(root / name), "status": "passed",
                 "assertionResults": [{"status": "passed", "fullName": str(j)}
                                      for j in range(12 if i < 2 else 13)]}
                for i, name in enumerate(suites)]
        report = dict(success=True, numPassedTests=128, numTotalTests=128, testResults=rows)
        normalize = parity["jest_results"]
        self.assertEqual(len(normalize(root, report, suites, 128)), 128)
        with self.assertRaisesRegex(ValueError, "Incomplete"):
            normalize(root, report, suites, 129)
        rows[0]["name"] = rows[1]["name"]
        with self.assertRaisesRegex(ValueError, "Unexpected Jest suite"):
            normalize(root, report, suites, 128)

    def test_labeler_results_compare_names_and_reject_skips(self):
        def report(root):
            suites = parity["LABELER_SUITES"]
            total = sum(suites.values())
            return {
                "success": True, "numPassedTests": total, "numTotalTests": total,
                "testResults": [
                    {"name": str(root / name), "status": "passed",
                     "assertionResults": [{"status": "passed", "fullName": "matches file"}
                                          for _ in range(count)]}
                    for name, count in sorted(suites.items())
                ],
            }

        with tempfile.TemporaryDirectory() as tmp:
            left, right = Path(tmp) / "reference", Path(tmp) / "candidate"
            normalize = parity["labeler_results"]
            expected = normalize(left, report(left))
            candidate = report(right)
            candidate["testResults"].reverse()
            self.assertEqual(expected, normalize(right, candidate))
            case = candidate["testResults"][0]["assertionResults"][0]
            case["fullName"] = "different assertion"
            self.assertNotEqual(expected, normalize(right, candidate))
            case["status"] = "pending"
            with self.assertRaisesRegex(ValueError, "passing named test"):
                normalize(right, candidate)
            candidate["testResults"].pop(0)
            with self.assertRaisesRegex(ValueError, "Incomplete"):
                normalize(right, candidate)
            with self.assertRaises(ValueError):
                normalize(right, report(left))
            reduced = report(right)
            reduced["testResults"][0]["assertionResults"].pop()
            reduced["numPassedTests"] -= 1
            reduced["numTotalTests"] -= 1
            with self.assertRaisesRegex(ValueError, "Unexpected Jest suite"):
                normalize(right, reduced)

    def test_ignored_output_and_link_changes_are_visible(self):
        with tempfile.TemporaryDirectory() as tmp:
            left, right = Path(tmp) / "npm", Path(tmp) / "mod"
            for root in (left, right):
                (root / ".git").mkdir(parents=True)
                (root / ".git/config").write_text(root.name)
                (root / "node_modules").mkdir()
                (root / "node_modules/.package-lock.json").write_text(root.name)
                (root / ".gitignore").write_text("dist/\n")
                (root / "dist").mkdir()
                (root / "dist/index.js").write_bytes(b"ready")
                (root / "entry").symlink_to("dist/index.js")
            compare = parity["compare_projects"]
            original = compare(left, right, "clean")
            self.assertNotIn(".git/config", original)
            self.assertNotIn("node_modules/.package-lock.json", original)
            target = right / "dist/index.js"
            mode = target.stat().st_mode
            target.write_bytes(b"other")
            with self.assertRaisesRegex(SystemExit, "dist/index.js"):
                compare(left, right, "ci", original)
            target.write_bytes(b"ready")
            target.chmod(mode ^ 0o100)
            with self.assertRaisesRegex(SystemExit, "dist/index.js"):
                compare(left, right, "ci", original)
            target.chmod(mode)
            (right / "entry").unlink()
            (right / "entry").symlink_to("./dist/index.js")
            with self.assertRaisesRegex(SystemExit, "entry"):
                compare(left, right, "ci", original)


if __name__ == "__main__":
    unittest.main()
