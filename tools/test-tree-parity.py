"""Check the differential harness independently of either package manager."""
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
import hashlib
import io
import json
import os
import runpy
import subprocess
import sys
import tarfile
import tempfile
from unittest.mock import patch
import unittest

harness = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))
snapshot = harness["snapshot"]
summary = harness["summary"]


class ProjectPins(unittest.TestCase):
    def test_corpus_is_pinned_and_distinct(self):
        projects = Path(__file__).with_name("projects.txt").read_text().splitlines()
        harness["validate_projects"](projects)
        self.assertGreaterEqual(len(projects), 87)

    def test_oracle_is_the_pinned_cli_entry(self):
        check = harness["pinned_npm"]
        with tempfile.TemporaryDirectory() as tmp:
            package = Path(tmp).resolve()
            cli = package / "bin/npm-cli.js"
            cli.parent.mkdir()
            cli.touch()
            manifest = package / "package.json"
            for data in ('{"name":"npm","version":"11.21.3"}', '{"name":"other","version":"12.2.3"}', '[]'):
                manifest.write_text(data)
                with self.subTest(data=data), self.assertRaises(ValueError):
                    check(cli)
            manifest.write_text('{"name":"npm","version":"12.2.3"}')
            self.assertEqual(check(cli), cli)
            other = cli.with_name("npx-cli.js")
            other.touch()
            with self.assertRaises(ValueError):
                check(other)

    def test_parallel_schedule_keeps_shards_and_serial_order(self):
        schedule = harness["scheduled_projects"]
        projects = Path(__file__).with_name("projects.txt").read_text().splitlines()
        git = harness["GIT_PROJECT"]
        self.assertIn(git, projects)
        for shard in range(4):
            rows = projects[shard::4]
            expected = [row for row in rows if row == git]
            expected.extend(row for row in rows if row.startswith("npm/cli "))
            expected.extend(row for row in rows if row != git and not row.startswith("npm/cli "))
            self.assertEqual(schedule(rows, 2), expected)
            self.assertEqual(schedule(rows, 1), rows)
        axios, jquery, npm = projects[:3]
        self.assertEqual(schedule(projects[:3], 2), [npm, axios, jquery])
        self.assertEqual(schedule(projects[:3], 1), projects[:3])
        self.assertEqual(schedule([axios, npm, git, jquery], 2), [git, npm, axios, jquery])

    def test_corpus_shards_keep_every_pin_and_balance_the_git_dependency(self):
        split = harness["corpus_shards"]
        projects = Path(__file__).with_name("projects.txt").read_text().splitlines()
        git = harness["GIT_PROJECT"]
        for pins in (projects, list(reversed(projects)), [p for p in projects if p != git]):
            groups = split(pins)
            self.assertEqual(len(groups), 4)
            self.assertCountEqual([p for group in groups for p in group], pins)
            self.assertEqual(split(pins), groups)
            weights = [len(group) + 9 * (git in group) for group in groups]
            self.assertLessEqual(max(weights) - min(weights), 1)
            if git in pins:
                self.assertEqual(groups[pins.index(git) % 4][0], git)
            else:
                self.assertEqual(groups, [pins[i::4] for i in range(4)])

    def test_sharded_commands_account_for_all_pins_and_propagate_failure(self):
        pins = Path(__file__).with_name("projects.txt").read_text().splitlines()
        groups = harness["corpus_shards"](pins)
        failed = harness["GIT_PROJECT"]
        main = harness["main"]

        def compare(args, line):
            if line == failed and args.production:
                raise ValueError("simulated difference")
            return {"entries": 1, "hidden_sha256": None}

        with patch.dict(main.__globals__, compare=compare, pinned_npm=lambda p: p):
            for index, group in enumerate(groups):
                for mode in ([], ["--install"], ["--production"]):
                    argv = ["tree-parity.py", "mod", "npm", "--all", "--jobs", "2", "--shard", str(index), *mode]
                    out, err = io.StringIO(), io.StringIO()
                    with patch.object(sys, "argv", argv), redirect_stdout(out), redirect_stderr(err):
                        with self.assertRaises(SystemExit) as exit_info:
                            main()
                    should_fail = failed in group and mode == ["--production"]
                    self.assertEqual(exit_info.exception.code, int(should_fail))
                    rows = [json.loads(s) for s in out.getvalue().splitlines() if s.startswith("{")]
                    self.assertCountEqual([row["project"] for row in rows], group)
                    self.assertEqual(sum("error" in row for row in rows), int(should_fail))
                    times = [json.loads(s.removeprefix("Project duration ")) for s in err.getvalue().splitlines()]
                    self.assertCountEqual([t["project"] for t in times], [pin.split()[0] for pin in group])
                    for row in rows:
                        self.assertNotIn("seconds", row)
                    for timing in times:
                        self.assertEqual(timing["shard"], index)
                        self.assertEqual(timing["command"], "install" if mode == ["--install"] else "ci")
                        self.assertEqual(timing["omit"], ["dev"] if mode == ["--production"] else [])
                        self.assertGreaterEqual(timing["seconds"], 0)

    def test_reject_ambiguous_or_unpinned_inputs(self):
        sha = "a" * 40
        for projects in ([], [""], ["org/name main"], ["org/name abcdef1"],
                         [f"org/.. {sha}"], [f"org/name {sha} extra"],
                         [f"org/name {sha}", f"Org/Name {'b' * 40}"]):
            with self.subTest(projects=projects), self.assertRaises(ValueError):
                harness["validate_projects"](projects)


class ComparisonTotals(unittest.TestCase):
    def test_failures_are_not_counted_as_missing_locks(self):
        counts = harness["totals"]([
            {"entries": 14, "hidden_sha256": "digest"},
            {"entries": 2, "hidden_sha256": None},
            {"error": "unavailable archive"},
        ])
        self.assertEqual(counts, dict(identical=2, failures=1, entries=16, hidden=1, absent=1))


class TreeComparison(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for name in ("package.json", "package-lock.json"):
            (self.root / name).write_bytes(b"{}")
        self.modules = self.root / "node_modules"
        self.hidden = self.modules / ".package-lock.json"

    def test_bin_diagnostics_count_every_difference_without_logging_bodies(self):
        key = "node_modules/@scope/app/node_modules/.bin/run.cmd"
        left, right = self.root / "npm", self.root / "mod"
        for root, data in ((left, b"private\r\n"), (right, b"private\n")):
            (root / key).parent.mkdir(parents=True)
            (root / key).write_bytes(data)
        before = {key: ("644", "a"), "absent": ("644", "b"), "mode": ("644", "c")}
        after = {key: ("644", "d"), "extra": ("644", "e"), "mode": ("755", "c")}
        result = harness["describe_changes"](left, right, before, after, before.keys() | after.keys())
        self.assertEqual(result["counts"], dict(bin_content=1, extra=1, missing=1, mode_or_type=1))
        self.assertNotIn("private", str(result))
        self.assertEqual(result["bin_samples"][".cmd"],
                         dict(path=key, sizes=[9, 8], offset=7, line=1, crlf_only=True))

    def test_git_archive_uses_the_exact_pin_and_survives_offline_replays(self):
        reference = self.root / "reference"
        reference.mkdir()
        git = ["git", "-C", str(reference)]
        subprocess.run([*git, "init", "-q", "--object-format=sha1"], check=True)
        for name in ("package.json", "package-lock.json"):
            (reference / name).write_bytes((self.root / name).read_bytes())
        subprocess.run([*git, "add", "package.json", "package-lock.json"], check=True)
        subprocess.run([*git, "-c", "user.name=Fixture", "-c", "user.email=test@example.invalid",
                        "-c", "commit.gpgsign=false", "commit", "-q", "-m", "Pin fixture"], check=True)
        sha = subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip()
        projects = [f"npm/cli {sha}"]
        archives = self.root / "archives"
        archive = archives / "npm_cli.tgz"
        prepare = harness["prepare_npm_checkout"]
        prepare(["other/project " + sha], self.root / "unused", archives)
        self.assertFalse((self.root / "unused").exists())
        with self.assertRaisesRegex(ValueError, "revision"):
            prepare(["npm/cli " + "0" * 40], reference, archives)
        self.assertFalse(archive.exists())
        prepare(projects, reference, archives)
        for mode in ("ci", "production", "install"):
            destination = self.root / mode
            with patch("subprocess.run", side_effect=AssertionError("unexpected fetch")):
                harness["extract_project"]("npm/cli", sha, archive, destination)
            lock = destination / f"cli-{sha}" / "package-lock.json"
            self.assertEqual(lock.read_bytes(), b"{}")
            lock.write_bytes(b"changed")
        (reference / "package.json").write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "clean"):
            prepare(projects, reference, archives)
        with self.assertRaisesRegex(ValueError, "revision"):
            harness["extract_project"]("npm/cli", "1" * 40, archive, self.root / "wrong")

    def test_cache_publishes_only_complete_pinned_archives(self):
        archive = self.root / "source.tgz"
        extract = harness["extract_project"]

        def fetch(args, check):
            self.assertTrue(check)
            self.assertEqual(args[args.index("--max-time") + 1], "600")
            self.assertEqual(args[args.index("--retry-max-time") + 1], "660")
            self.assertEqual(args[args.index("--speed-time") + 1], "60")
            path = args[-1]
            if mode == "timeout":
                path.write_bytes(b"partial")
                raise subprocess.CalledProcessError(28, args)
            with tarfile.open(path, "w:gz", pax_headers={"comment": mode}) as tar:
                tar.add(self.root / "package.json", "project/package.json")

        with patch("subprocess.run", side_effect=fetch) as curl:
            mode = "timeout"
            with self.assertRaises(subprocess.CalledProcessError):
                extract("npm/cli", "pin", archive, self.root / "ci")
            self.assertFalse(archive.exists())
            mode = "wrong"
            with self.assertRaisesRegex(ValueError, "Unexpected revision"):
                extract("npm/cli", "pin", archive, self.root / "ci")
            self.assertFalse(archive.exists())
            mode = "pin"
            for run in ("ci", "install", "production"):
                extract("npm/cli", "pin", archive, self.root / run)
                self.assertEqual((self.root / run / "project/package.json").read_bytes(), b"{}")
            self.assertEqual(curl.call_count, 3)

    def test_empty_project_and_missing_lock(self):
        self.assertEqual(len(snapshot(self.root)), 2)
        self.modules.mkdir()
        with self.assertRaisesRegex(ValueError, "Missing hidden lock"):
            snapshot(self.root)

    def test_snapshot_reads_every_block_and_ignores_unrelated_workspace_files(self):
        self.modules.mkdir()
        self.hidden.write_bytes(b"{}")
        workspace = self.root / "packages" / "client"
        nested = workspace / "node_modules" / "日本語"
        nested.mkdir(parents=True)
        (workspace / "package.json").write_bytes(b"ignored")
        payloads = {
            "full": bytes(range(256)) * 1024,
            "partial": bytes(range(255, -1, -1)) * 2048 + b"!",
            "empty": b"",
            "short": b"end",
        }
        for name, payload in payloads.items():
            (nested / name).write_bytes(payload)
        entries = snapshot(self.root)
        self.assertNotIn("packages/client/package.json", entries)
        self.assertIn("packages/client/node_modules", entries)
        for name, payload in payloads.items():
            key = "packages/client/node_modules/日本語/" + name
            self.assertEqual(entries[key][1], hashlib.sha256(payload).hexdigest())

    def test_imported_tree_allows_only_an_absent_hidden_lock(self):
        package = self.modules / "fixture"
        package.mkdir(parents=True)
        data = package / "asset.js"
        data.write_bytes(b"right")
        self.hidden.write_bytes(b"{}")
        reference = snapshot(self.root)
        self.hidden.unlink()
        with self.assertRaisesRegex(ValueError, "Missing hidden lock"):
            snapshot(self.root)
        expected = {key: value for key, value in reference.items() if key != harness["HIDDEN"]}
        self.assertEqual(snapshot(self.root, allow_missing_hidden=True), expected)
        data.write_bytes(b"wrong")
        self.assertNotEqual(snapshot(self.root, allow_missing_hidden=True), expected)
        self.hidden.mkdir()
        with self.assertRaisesRegex(ValueError, "Missing hidden lock"):
            snapshot(self.root, allow_missing_hidden=True)

    def test_hidden_lock_bytes_and_workspace_contents(self):
        self.modules.mkdir()
        self.hidden.write_bytes(b"{}")
        before = snapshot(self.root)
        self.hidden.write_bytes(b"{}\n")
        after = snapshot(self.root)
        self.assertNotEqual(before, after)
        self.assertNotEqual(summary(before)["hidden_sha256"], summary(after)["hidden_sha256"])
        self.assertNotEqual(summary(before)["tree_sha256"], summary(after)["tree_sha256"])
        nested = self.root / "packages" / "client" / "node_modules" / "nested"
        nested.mkdir(parents=True)
        (nested / ".config").write_bytes(b"one")
        changed = snapshot(self.root)
        self.assertNotEqual(after, changed)
        (nested / ".config").write_bytes(b"two")
        self.assertNotEqual(changed, snapshot(self.root))

    @unittest.skipUnless(os.name == "posix", "POSIX directory links")
    def test_directory_links_do_not_expand_or_hide_workspace_modules(self):
        self.modules.mkdir()
        self.hidden.write_bytes(b"{}")
        target = self.root / "packages" / "pkg" / "node_modules" / "leaf"
        target.mkdir(parents=True)
        (target / "asset").write_bytes(b"ok")
        (self.modules / "pkg").symlink_to("../packages/pkg", target_is_directory=True)
        (target / "cycle").symlink_to("..", target_is_directory=True)
        entries = snapshot(self.root)
        self.assertEqual(entries["node_modules/pkg"][1], "../packages/pkg")
        self.assertFalse(any(name.startswith("node_modules/pkg/") for name in entries))
        prefix = "packages/pkg/node_modules/leaf/"
        self.assertEqual(entries[prefix + "asset"][1], hashlib.sha256(b"ok").hexdigest())
        self.assertEqual(entries[prefix + "cycle"][1], "..")
        self.assertEqual(summary(entries)["symlinks"], 2)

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
        info = summary(initial)
        self.assertEqual((info["files"], info["directories"], info["symlinks"]), (4, 1, 1))
        self.assertEqual(info, summary(dict(reversed(list(initial.items())))))
        (self.modules / ".bin").mkdir()
        self.assertNotEqual(info["tree_sha256"], summary(snapshot(self.root))["tree_sha256"])
        (self.modules / ".bin").rmdir()
        script.chmod(0o755)
        executable = snapshot(self.root)
        self.assertNotEqual(initial, executable)
        link.unlink()
        link.symlink_to("./script")
        self.assertNotEqual(executable, snapshot(self.root))


if __name__ == "__main__":
    unittest.main()
