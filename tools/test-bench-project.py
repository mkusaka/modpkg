"""Exercise bench-project.py with disposable inputs and no external registry."""
import hashlib
import json
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

bench = runpy.run_path(str(Path(__file__).with_name("bench-project.py")))


class Replay(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.project = "typicode/lowdb"
        self.mod = self.root / "mod"
        self.mod.write_bytes(b"test binary")
        self.npm = self.root / "npm/bin/npm-cli.js"
        self.npm.parent.mkdir(parents=True)
        self.npm.touch()
        (self.npm.parent.parent / "package.json").write_text('{"name":"npm","version":"12.2.3"}')
        self.cache = self.root / "seed"
        self.seed = self.cache / "_cacache/content"
        self.seed.parent.mkdir(parents=True)
        self.seed.write_bytes(b"original")
        self.checkout = self.root / "checkout"
        self.checkout.mkdir()
        self.inputs = {"package.json": b'{"name":"demo"}', "package-lock.json": b'{"lockfileVersion":3}'}
        for name, data in self.inputs.items():
            (self.checkout / name).write_bytes(data)
        revision = bench["PINS"][self.project][0]
        pin = (revision, *(hashlib.sha256(b).hexdigest() for b in self.inputs.values()))
        pins = patch.dict(bench["PINS"], {self.project: pin})
        pins.start()
        self.addCleanup(pins.stop)
        self.calls = []

    def replay(self, runs=2, **options):
        return bench["replay"](self.mod, self.npm, self.project, self.checkout, self.cache, runs, **options)

    def measure(self, command, *, env, cwd, timeout):
        self.assertEqual(command[0], sys.executable)
        self.assertEqual(command[1].name, "measure-command.py")
        self.assertLessEqual(timeout, 200)
        for arg in ("ci", "--offline", "--ignore-scripts", "--no-fund", "--no-audit"):
            self.assertIn(arg, command)
        for key in ("NPM_TOKEN", "NODE_OPTIONS", "HTTPS_PROXY"):
            self.assertNotIn(key, env)
        self.assertEqual(env["npm_config_offline"], "true")
        self.assertTrue(Path(env["HOME"]).is_dir())
        self.assertNotEqual(cwd, self.checkout)
        self.assertEqual({p.name for p in cwd.iterdir()}, set(self.inputs))
        cache = Path(command[command.index("--cache") + 1])
        self.assertNotEqual(cache, self.cache)
        runner = "mod" if command[2] == self.mod else "npm"
        if runner == "npm":
            self.assertEqual(command[2:4], ["node", self.npm])
        record = cache / "_cacache/content"
        self.assertIn(record.read_bytes(), (b"original", runner.encode()))
        record.write_bytes(runner.encode())
        self.calls.append(runner)
        (cwd / "node_modules/dep").mkdir(parents=True)
        (cwd / "node_modules/dep/index.js").write_bytes(b"fixture")
        (cwd / bench["TREE"]["HIDDEN"]).write_bytes(b"hidden")
        return json.dumps({"elapsed_ms": len(self.calls), "max_rss_bytes": 900}).encode()

    def test_replay_and_isolation(self):
        with patch("subprocess.check_output", self.measure):
            result = self.replay()
        self.assertEqual(self.calls, ["npm", "mod", "npm", "mod", "mod", "npm"])
        self.assertEqual(result["median_ms"], {"npm": 4.5, "mod": 4.5})
        self.assertEqual([r["elapsed_ms"] for r in result["samples"]], [3, 4, 5, 6])
        self.assertEqual(result["tree"]["hidden_sha256"], hashlib.sha256(b"hidden").hexdigest())
        self.assertEqual(self.seed.read_bytes(), b"original")
        self.assertFalse((self.checkout / "node_modules").exists())

    def test_cold_pairs_start_empty_and_compare_to_an_offline_reference(self):
        caches = set()

        def measure(command, *, env, cwd, timeout):
            if len(self.calls) < 2:
                return self.measure(command, env=env, cwd=cwd, timeout=timeout)
            self.assertNotIn("--offline", command)
            self.assertEqual(env["npm_config_offline"], "false")
            for flag in ("--ignore-scripts", "--no-audit", "--no-fund"):
                self.assertIn(flag, command)
            cache = Path(command[command.index("--cache") + 1])
            self.assertNotIn(cache, caches)
            self.assertEqual(list(cache.iterdir()), [])
            caches.add(cache)
            (cache / "marker").touch()
            self.calls.append("cold")
            (cwd / "node_modules/dep").mkdir(parents=True)
            (cwd / "node_modules/dep/index.js").write_bytes(b"fixture")
            (cwd / bench["TREE"]["HIDDEN"]).write_bytes(b"hidden")
            return b'{"elapsed_ms":1}'

        with patch("subprocess.check_output", measure):
            result = self.replay(cold=True)
        self.assertFalse(result["offline"])
        self.assertTrue(result["validation_offline"])
        self.assertEqual(result["cache_state"], "empty")
        self.assertEqual(len(caches), 4)
        self.assertEqual(self.seed.read_bytes(), b"original")

    def test_refuses_input_and_tree_drift_even_after_warmup(self):
        for name in ("package.json", "package-lock.json", "node_modules/.package-lock.json",
                     "node_modules/dep/index.js"):
            self.calls.clear()

            def mutate(command, **opts):
                value = self.measure(command, **opts)
                if len(self.calls) == 4:
                    (opts["cwd"] / name).write_bytes(b"changed")
                return value

            with self.subTest(name=name), patch("subprocess.check_output", mutate):
                with self.assertRaisesRegex(ValueError, "Changed benchmark input|mismatches"):
                    self.replay()

    def test_missing_cache_or_wrong_revision_does_not_start_a_child(self):
        with patch("subprocess.check_output") as measure:
            for count in (0, 11):
                with self.assertRaises(ValueError):
                    self.replay(count)
            self.seed.unlink()
            self.seed.parent.rmdir()
            with self.assertRaisesRegex(ValueError, "prepopulated"):
                self.replay()
            (self.checkout / "package-lock.json").write_text("{}")
            with self.assertRaisesRegex(ValueError, "does not match"):
                self.replay()
            measure.assert_not_called()

    def test_real_measurement_helper_with_synthetic_installer(self):
        # Exercise the actual bounded subprocess and resource-counter path.
        state = bench["isolated"](self.root / "sample", self.seed.parent)
        project = self.root / "trial"
        project.mkdir()
        stub = """
from pathlib import Path
import os, sys
assert os.environ['npm_config_offline'] == 'true'
assert '--ignore-scripts' in sys.argv and '--offline' in sys.argv
Path('node_modules').mkdir()
Path('node_modules/.package-lock.json').write_bytes(b'{}')
"""
        sample, tree = bench["trial"]([sys.executable, "-c", stub], self.inputs, state, project)
        self.assertIn("elapsed_ms", sample)
        self.assertIn("max_rss_bytes", sample)
        self.assertIn("node_modules/.package-lock.json", tree)

    def test_never_retries_offline_failure(self):
        miss = subprocess.CalledProcessError(1, "npm ci --offline")
        with patch("subprocess.check_output", side_effect=miss) as measure:
            with self.assertRaises(subprocess.CalledProcessError):
                self.replay()
        self.assertEqual(measure.call_count, 1)


if __name__ == "__main__":
    unittest.main()
