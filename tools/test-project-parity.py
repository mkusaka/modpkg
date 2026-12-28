"""Regressions for project outputs not covered by the node_modules snapshot."""
from pathlib import Path
import runpy
import tempfile
import unittest

parity = runpy.run_path(str(Path(__file__).with_name("project-parity.py")))


class LifecycleOutputTests(unittest.TestCase):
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
