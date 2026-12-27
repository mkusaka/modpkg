"""Check the differential harness independently of either package manager."""
from pathlib import Path
import os
import runpy
import tempfile
import unittest

snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]


class TreeComparison(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for name in ("package.json", "package-lock.json"):
            (self.root / name).write_bytes(b"{}")
        self.modules = self.root / "node_modules"
        self.hidden = self.modules / ".package-lock.json"

    def test_empty_project_and_missing_lock(self):
        self.assertEqual(len(snapshot(self.root)), 2)
        self.modules.mkdir()
        with self.assertRaisesRegex(ValueError, "Missing hidden lock"):
            snapshot(self.root)

    def test_hidden_lock_bytes_and_workspace_contents(self):
        self.modules.mkdir()
        self.hidden.write_bytes(b"{}")
        before = snapshot(self.root)
        self.hidden.write_bytes(b"{}\n")
        after = snapshot(self.root)
        self.assertNotEqual(before, after)
        nested = self.root / "packages" / "client" / "node_modules" / "nested"
        nested.mkdir(parents=True)
        (nested / ".config").write_bytes(b"one")
        changed = snapshot(self.root)
        self.assertNotEqual(after, changed)
        (nested / ".config").write_bytes(b"two")
        self.assertNotEqual(changed, snapshot(self.root))

    @unittest.skipUnless(os.name == "posix", "POSIX permissions and links")
    def test_modes_and_literal_targets(self):
        self.modules.mkdir()
        self.hidden.write_bytes(b"{}")
        script = self.modules / "script"
        script.write_bytes(b"hello")
        script.chmod(0o644)
        link = self.modules / "bin"
        link.symlink_to("script")
        initial = snapshot(self.root)
        script.chmod(0o755)
        executable = snapshot(self.root)
        self.assertNotEqual(initial, executable)
        link.unlink()
        link.symlink_to("./script")
        self.assertNotEqual(executable, snapshot(self.root))


if __name__ == "__main__":
    unittest.main()
