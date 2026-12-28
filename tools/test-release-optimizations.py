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
