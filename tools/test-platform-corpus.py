"""Exercise the manual replay through the real comparator without network access."""
import io
import os
import sys
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
import runpy
import subprocess
import tarfile
import tempfile
import threading
import unittest
from unittest.mock import patch

corpus = runpy.run_path(str(Path(__file__).with_name("platform-corpus.py")))
projects = corpus["selected"]((Path(__file__).with_name("projects.txt")).read_text().splitlines())


class PlatformCorpus(unittest.TestCase):
    def test_required_pins(self):
        self.assertEqual([line.split()[0] for line in projects], list(corpus["PROJECTS"]))
        for invalid in (projects[1:], projects + [projects[0]], [projects[0] + "x", *projects[1:]]):
            with self.assertRaises(ValueError):
                corpus["selected"](invalid)

    def test_complete_modes_and_strict_bytes(self):
        archives = []
        installs = []

        def run(args, **options):
            if args[0] == "curl":
                revision = args[-3].split("/")[-1]
                archives.append(revision)
                with tarfile.open(args[-1], "w:gz", pax_headers={"comment": revision}) as tar:
                    for name in ("package.json", "package-lock.json"):
                        member = tarfile.TarInfo(f"project/{name}")
                        member.size = 2
                        tar.addfile(member, io.BytesIO(b"{}"))
            else:
                self.assertEqual(options["timeout"], 600 if sys.platform == "win32" else 360)
                root = options["cwd"]
                installs.append((root.parent.name, args))
                modules = root / "node_modules"
                bins = modules / ".bin"
                bins.mkdir(parents=True)
                native = root.parent.name == "mod"
                # Only differ in the CRLF of an executable shim or the final
                # byte of a hidden lock. Neither is safe to filter out.
                shim = b"shim\n" if native and "install" in args else b"shim\r\n"
                (bins / "tool.cmd").write_bytes(shim)
                lock = b"{}\n" if native and "--omit=dev" in args else b"{}"
                (modules / ".package-lock.json").write_bytes(lock)
            return subprocess.CompletedProcess(args, 0)

        timing = io.StringIO()
        with tempfile.TemporaryDirectory() as tmp, patch("subprocess.run", side_effect=run), \
                redirect_stderr(timing):
            rows = list(corpus["replay"](Path("mod"), Path("npm-cli.js"), projects, Path(tmp)))
        lines = timing.getvalue().splitlines()
        self.assertEqual(len(lines), 9)
        for line, row in zip(lines, rows, strict=True):
            self.assertRegex(line, r"^Platform timing \S+ (ci|install|production): npm=\S+ mod=\S+ snapshots=\S+ total=\S+$")
            self.assertTrue({"timings", "snapshots", "total"}.isdisjoint(row))
        self.assertEqual(archives, [line.split()[1] for line in projects])
        self.assertEqual(len(installs), 18)
        for _, args in installs:
            self.assertIn("--ignore-scripts", args)
            self.assertIn("--prefer-offline", args)
            self.assertFalse(any(str(flag).startswith("--allow-") for flag in args))
        self.assertEqual(len(rows), 9)
        for i, project in enumerate(projects):
            clean, install, production = rows[i * 3:i * 3 + 3]
            self.assertEqual(clean["project"], project)
            self.assertEqual(clean["command"], "ci")
            self.assertEqual(clean["public_sha256"], clean["hidden_sha256"])
            self.assertEqual(install["command"], "install")
            self.assertIn("node_modules/.bin/tool.cmd", install["error"])
            self.assertEqual(production["omit"], ["dev"])
            self.assertIn("node_modules/.package-lock.json", production["error"])

    def test_two_workers_isolate_caches_and_keep_errors_in_pin_order(self):
        ready = threading.Barrier(2, timeout=15)
        started = []

        def compare(args, project):
            if not args.install and not args.production:
                started.append(project)
                if len(started) <= 2:
                    ready.wait()
            if project == projects[1] and args.install:
                raise ValueError("simulated difference")
            return {"cache": args.cache, "archive_dir": args.archives}

        run = corpus["parallel_replay"]
        timing = io.StringIO()
        with tempfile.TemporaryDirectory() as tmp, patch.dict(run.__globals__, compare=compare), \
                redirect_stderr(timing):
            rows = list(run(Path("mod"), Path("npm-cli.js"), projects, Path(tmp)))
        self.assertCountEqual(
            [line.split(":")[0] for line in timing.getvalue().splitlines()],
            [f"Platform timing {project.split()[0]} {mode}" for project in projects
             for mode in ("ci", "install", "production")],
        )
        self.assertCountEqual(started[:2], [projects[2], projects[0]])
        self.assertEqual([row["project"] for row in rows], [p for p in projects for _ in range(3)])
        self.assertEqual([i for i, row in enumerate(rows) if "error" in row], [4])
        self.assertEqual(rows[4]["error"], "simulated difference")
        for index, row in enumerate(rows):
            if "error" not in row:
                root = Path(tmp) / str(index // 3)
                self.assertEqual(row["cache"], root / "cache")
                self.assertEqual(row["archive_dir"], root / "archives")

    def test_error_in_summary_fails_job(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            mod = root / "mod"
            mod.touch()
            npm = root / "bin/npm-cli.js"
            npm.parent.mkdir()
            npm.touch()
            (root / "package.json").write_text('{"name":"npm","version":"12.2.3"}')
            summary = root / "summary"
            output = io.StringIO()
            timing = io.StringIO()
            rows = [{"error": "first project failed"}, {"entries": 3}]
            with patch.dict(os.environ, GITHUB_STEP_SUMMARY=str(summary)), \
                    patch.object(sys, "argv", ["platform-corpus", str(mod), str(npm)]), \
                    patch.dict(corpus["main"].__globals__, replay=lambda *args: iter(rows)), \
                    redirect_stdout(output), redirect_stderr(timing):
                self.assertEqual(corpus["main"](), 1)
            self.assertIn("Platform replay: 2 rows, 1 worker(s)", timing.getvalue())
            self.assertEqual(len(output.getvalue().splitlines()), 2)
            self.assertIn(output.getvalue(), summary.read_text())


if __name__ == "__main__":
    unittest.main()
