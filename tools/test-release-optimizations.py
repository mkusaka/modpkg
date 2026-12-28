"""Validate the release comparison controls without downloading or compiling."""
import json
from pathlib import Path
import runpy
import subprocess
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import patch


HERE = Path(__file__).resolve().parent
driver = runpy.run_path(str(HERE / "release-optimizations.py"))
startup = runpy.run_path(str(HERE / "bench-startup.py"))


class Profiles(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.work = Path(tmp.name).resolve()

    def test_reject_changed_inputs_before_installing(self):
        pins = runpy.run_path(str(HERE / "bench-project.py"))["PINS"]
        head = pins["typicode/lowdb"][0]
        with patch("subprocess.check_output", side_effect=[head, b"{}", b"{}"]), \
                patch("subprocess.run") as run:
            with self.assertRaisesRegex(ValueError, "package.json does not match"):
                driver["seed_projects"](self.work, "npm-cli.js")
            self.assertEqual([item.args[0][0] for item in run.call_args_list], ["git", "git"])

    def test_balanced_allocator_project_replays_require_seeded_inputs(self):
        args = SimpleNamespace(oracle="npm-cli.js", projects=self.work, runs=3)
        with patch.dict(driver["TOOLS"], {"system_allocator": lambda: ("ld", "jemalloc")}), \
                patch("subprocess.run") as run:
            driver["allocator"](self.work / "base", args)
            calls = [call.args[0] for call in run.call_args_list]
            self.assertEqual([argv[2] for argv in calls],
                             ["allocator", "allocator", "allocator-project", "allocator-project"])
            for name, argv in zip(("typicode/lowdb", "actions/checkout"), calls[2:], strict=True):
                self.assertEqual(argv[5:], (name, self.work / name, "--runs", "4"))
            args.projects = None
            run.reset_mock()
            driver["allocator"](self.work / "base", args)
            self.assertEqual(run.call_count, 2)

    def test_allocator_applies_only_to_the_candidate_binary(self):
        probe = driver["TOOLS"]
        binary = self.work / "mod"
        oracle = self.work / "npm-cli.js"
        binary.touch()
        oracle.touch()
        library = self.work / "libjemalloc.so.2"
        library.touch()
        args = SimpleNamespace(mode="allocator-project", binary=binary, oracle=oracle,
                               project="actions/checkout", inputs=self.work / "seed", runs=6)
        tools = {"system_allocator": lambda: ("ld", str(library))}
        with patch.dict(probe["run"].__globals__, tools), \
                patch("subprocess.check_output", side_effect=["libc.so.6", "libc.so.6 libjemalloc.so.2"]), \
                patch("subprocess.run") as run, patch("builtins.print"):
            probe["run"](args, self.work)
            argv = run.call_args.args[0]
            self.assertEqual(argv[3], oracle)
            self.assertIn("--preload", argv[2].read_text())
            self.assertNotIn("--preload", argv[argv.index("--baseline") + 1].read_text())
            self.assertNotIn("LD_PRELOAD", run.call_args.kwargs["env"])
            self.assertNotIn("--cold", argv)
            self.assertEqual(argv[6], args.inputs / "cache")
        with patch.dict(probe["run"].__globals__, tools), \
                patch("subprocess.check_output", side_effect=["libc.so.6", "libc.so.6 libjemalloc.so.2"]), \
                patch("subprocess.run", side_effect=lambda *a, **kw: binary.write_bytes(b"rebuilt")), \
                patch("builtins.print"), self.assertRaisesRegex(SystemExit, "changed during replay"):
            probe["run"](args, self.work)
        with patch.dict(probe["run"].__globals__, tools), \
                patch("subprocess.check_output", return_value="libc.so.6"), \
                self.assertRaisesRegex(SystemExit, "candidate"):
            probe["run"](args, self.work)

    def test_separate_training_and_evaluation(self):
        calls = []
        builds = []
        args = SimpleNamespace(oracle="npm-cli.js", projects=self.work, runs=3)

        def build(name, flags):
            builds.append((name, flags))
            return self.work / name

        def run(argv, **kwargs):
            calls.append(argv)
            if "train" in argv:
                raw = self.work / "raw"
                raw.mkdir()
                (raw / "mod-1.profraw").touch()
            if "typicode/lowdb" in argv:
                (self.work / "raw/project-1.profraw").write_bytes(b"profile")

        with patch("subprocess.run", side_effect=run):
            driver["pgo"](self.work, self.work / "base", build, "profdata", args)
        self.assertEqual([item[0] for item in builds], ["instrumented", "pgo"])
        self.assertIn("-Cprofile-generate=", builds[0][1])
        self.assertEqual(builds[1][1], f"-Cprofile-use={self.work / 'merged.profdata'}")
        merge = next(i for i, argv in enumerate(calls) if "merge" in argv)
        self.assertEqual([p.name for p in calls[merge][-2:]], ["mod-1.profraw", "project-1.profraw"])
        self.assertTrue(any("typicode/lowdb" in argv for argv in calls[:merge]))
        self.assertFalse(any("typicode/lowdb" in argv for argv in calls[merge:]))
        self.assertFalse(any("actions/checkout" in argv for argv in calls[:merge]))
        projects = [argv for argv in calls[merge:] if "actions/checkout" in argv]
        self.assertEqual(len(projects), 1)
        project = projects[0]
        self.assertEqual(project[2], self.work / "pgo")
        self.assertEqual(project[project.index("--baseline") + 1], self.work / "base")
        self.assertEqual(project[project.index("--runs") + 1], "4")
        self.assertNotIn("--cold", project)
        self.assertFalse(any("--baseline" in argv for argv in calls[:merge]))
        evaluation = next(argv for argv in calls if "compare" in argv)
        self.assertEqual(evaluation[evaluation.index("--origins") + 1], "2")

    def test_fresh_install_rejects_unexpected_changes(self):
        home = self.work / "home"
        with patch.dict("os.environ", {"NODE_OPTIONS": "ignored", "NPM_TOKEN": "ignored"}):
            env = startup["environment"](home)
        self.assertNotIn("NODE_OPTIONS", env)
        self.assertNotIn("NPM_TOKEN", env)
        self.assertEqual(env["npm_config_offline"], "true")
        home.mkdir()
        (home / "prior-run").touch()
        report = json.dumps({"added": 1, "removed": 0, "changed": 0}).encode()
        child = subprocess.CompletedProcess([], 0, report, b"")
        with patch("subprocess.run", return_value=child) as run:
            with self.assertRaisesRegex(RuntimeError, "empty install summary"):
                startup["launch"]("mod", "empty_install", home, env)
        self.assertFalse((home / "prior-run").exists())
        self.assertIn("--offline", run.call_args.args[0])
        self.assertIn("--ignore-scripts", run.call_args.args[0])


if __name__ == "__main__":
    unittest.main()
