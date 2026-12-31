"""Exercise bench-project.py with disposable inputs and no external registry."""
import hashlib
import json
import os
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
        self.base = self.root / "base"
        self.base.write_bytes(b"baseline binary")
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
        runner = {self.mod: "mod", self.base: "baseline"}.get(command[2], "npm")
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

    def test_seed_archives_count_distinct_installed_pins_above_the_memory_limit(self):
        import base64

        limit = 4 * 1024 * 1024
        packages = {"": {}, "node_modules/skipped": {}, "node_modules/local": {}}
        for name, size in (("exact", limit), ("large", limit + 1)):
            payload = b"x" * size
            digest = hashlib.sha512(payload).digest()
            key = digest.hex()
            path = self.seed.parent / "content-v2/sha512" / key[:2] / key[2:4] / key[4:]
            path.parent.mkdir(parents=True)
            path.write_bytes(payload)
            packages[f"node_modules/{name}"] = {"integrity": "sha512-" + base64.b64encode(digest).decode()}
        packages["node_modules/alias"] = packages["node_modules/large"]
        entries = packages.keys() - {"node_modules/skipped"}
        lock = json.dumps({"packages": packages})
        self.assertEqual(bench["seed_archives"](self.seed.parent, lock, entries), dict(
            installed=4, unmatched=1, unique=2, archive_bytes=2 * limit + 1,
            memory_limit=limit, large_count=1, large_bytes=limit + 1))
        path.write_bytes(b"y" * size)
        with self.assertRaisesRegex(ValueError, "Seed content differs"):
            bench["seed_archives"](self.seed.parent, lock, entries)

    def test_both_modes_require_the_same_binary_tree_and_locks(self):
        args = self.mod, self.npm, self.project, self.checkout, self.cache, 2
        compare = bench["paired_cache_reports"]
        with patch.object(subprocess, "check_output", self.measure):
            seeded = self.replay()
        empty = dict(seeded, cache_state="empty", offline=False)
        with patch.dict(compare.__globals__, replay=lambda *a, **kw: empty if kw.get("cold") else seeded):
            self.assertEqual(compare(*args), (seeded, empty))
            for key in ("public_sha256", "hidden_sha256", "tree_sha256"):
                with self.subTest(key=key), patch.dict(empty, tree={**seeded["tree"], key: "changed"}):
                    with self.assertRaisesRegex(ValueError, "tree differ"):
                        compare(*args)
            with patch.dict(empty, mod_sha256="changed"):
                with self.assertRaisesRegex(ValueError, "mod_sha256 differ"):
                    compare(*args)

    def test_replay_and_isolation(self):
        with patch("subprocess.check_output", self.measure):
            result = self.replay()
        self.assertEqual(self.calls, ["npm", "mod", "npm", "mod", "mod", "npm"])
        self.assertEqual(result["median_ms"], {"npm": 4.5, "mod": 4.5})
        self.assertEqual([r["elapsed_ms"] for r in result["samples"]], [3, 4, 5, 6])
        for sample in result["samples"]:
            self.assertEqual(sample["node_modules_bytes"], len(b"fixturehidden"))
            self.assertNotIn("write_minus_module_bytes", sample)
        self.assertEqual(result["tree"]["hidden_sha256"], hashlib.sha256(b"hidden").hexdigest())
        self.assertEqual(self.seed.read_bytes(), b"original")
        self.assertFalse((self.checkout / "node_modules").exists())

    def test_rebuilt_executable_cannot_label_earlier_samples(self):
        for target in (self.mod, self.base):
            for payload in (target.read_bytes(), b"new build"):
                with self.subTest(target=target.name, payload=payload):
                    self.calls.clear()
                    swapped = False

                    def measure(command, **options):
                        nonlocal swapped
                        output = self.measure(command, **options)
                        if command[2] == target and not swapped:
                            replacement = target.with_suffix(".new")
                            replacement.write_bytes(payload)
                            os.replace(replacement, target)
                            swapped = True
                        return output

                    with patch("subprocess.check_output", measure), self.assertRaisesRegex(
                            ValueError, "executable changed"):
                        self.replay(1, baseline=self.base)
                    self.assertTrue(swapped)

    def test_unchanged_executable_uses_consistent_handle_metadata(self):
        # Model the actual CPython 3.12 Windows stat/fstat discrepancy:
        # pathname stat may expose creation time and file-extension execute
        # bits, while fstat reports the handle's change time and mode.
        from types import SimpleNamespace

        for name in ("mod.exe", "bun"):
            with self.subTest(name=name):
                path = self.root / name
                path.write_bytes(b"unchanged executable")
                stat_path = Path.stat

                def incompatible_path_stat(candidate, *args, **kwargs):
                    info = stat_path(candidate, *args, **kwargs)
                    if candidate != path:
                        return info
                    return SimpleNamespace(st_dev=info.st_dev, st_ino=info.st_ino,
                                           st_mode=info.st_mode ^ 0o111, st_size=info.st_size,
                                           st_mtime_ns=info.st_mtime_ns,
                                           st_ctime_ns=info.st_ctime_ns - 10_000_000)

                with patch.object(Path, "stat", incompatible_path_stat):
                    program = bench["NativeExecutable"](path)
                    program.check()
                    program.check(contents=True)
                self.assertEqual(program.digest, hashlib.sha256(path.read_bytes()).hexdigest())
                with path.open("rb") as source:
                    self.assertEqual(program.stamp, program.identity(os.fstat(source.fileno())))

    def test_same_bytes_replacement_with_preserved_mtime_is_not_accepted(self):
        cls = bench["NativeExecutable"]
        program = cls(self.mod)
        before = self.mod.stat()
        replacement = self.root / "replacement"
        replacement.write_bytes(self.mod.read_bytes())
        os.utime(replacement, ns=(before.st_atime_ns, before.st_mtime_ns))
        os.replace(replacement, self.mod)
        with self.assertRaisesRegex(ValueError, "executable changed"):
            program.check()

    def test_path_replacement_after_final_hash_is_detected(self):
        cls = bench["NativeExecutable"]
        program = cls(self.mod)
        original_open = Path.open
        replacement = self.root / "replacement"
        replacement.write_bytes(self.mod.read_bytes())
        target = self.mod
        swapped = False

        class ReplaceAfterClose:
            def __init__(self, stream):
                self.stream = stream

            def __enter__(self):
                return self.stream

            def __exit__(self, *args):
                nonlocal swapped
                self.stream.close()
                os.replace(replacement, target)
                swapped = True

        def open_then_replace(candidate, *args, **kwargs):
            stream = original_open(candidate, *args, **kwargs)
            if candidate == target and not swapped:
                return ReplaceAfterClose(stream)
            return stream

        with patch.object(Path, "open", open_then_replace):
            with self.assertRaisesRegex(ValueError, "executable changed"):
                program.check(contents=True)
        self.assertTrue(swapped)

    def test_final_content_hash_catches_a_change_even_without_a_stamp_change(self):
        cls = bench["NativeExecutable"]
        program = cls(self.mod)
        self.mod.write_bytes(b"other bytes")
        # Some filesystems have coarse metadata. Do not depend on timestamps
        # alone to detect when later samples used different executable bytes.
        with patch.object(cls, "identity", return_value=program.stamp):
            program.check()
            with self.assertRaisesRegex(ValueError, "executable changed"):
                program.check(contents=True)

    def test_logical_output_can_exceed_reported_process_writes(self):
        def measure(command, **options):
            sample = json.loads(self.measure(command, **options))
            return json.dumps(dict(sample, read_operations=0, write_operations=1,
                                   read_bytes=0, write_bytes=5))

        with patch("subprocess.check_output", measure):
            result = self.replay(1)
        for sample in result["samples"]:
            self.assertEqual(sample["write_minus_module_bytes"], -8)
        self.assertEqual(result["median_mod_minus_npm"]["write_bytes"], 0)

    def test_invalid_project_measurements_cannot_enter_paired_results(self):
        for field, values in [("elapsed_ms", [None, "1", True, 0, -1, float("nan"), float("inf")]),
                              ("max_rss_bytes", [None, "1", True, 0, -1, 1.5])]:
            for value in values:
                self.calls.clear()

                def malformed(command, **options):
                    data = json.loads(self.measure(command, **options))
                    if len(self.calls) == 4:
                        if value is None:
                            del data[field]
                        else:
                            data[field] = value
                    return json.dumps(data)

                with self.subTest(field=field, value=value), patch("subprocess.check_output", malformed):
                    with self.assertRaisesRegex(ValueError, "Invalid project"):
                        self.replay()
                    self.assertEqual(len(self.calls), 4)

    def test_native_pairs_share_an_oracle_and_alternate_order_with_independent_caches(self):
        with patch("subprocess.check_output", self.measure):
            result = self.replay(baseline=self.base)
        self.assertEqual(self.calls, ["npm", "mod", "baseline", "npm", "baseline", "mod",
                                      "npm", "mod", "baseline"])
        self.assertEqual(result["baseline_sha256"], hashlib.sha256(b"baseline binary").hexdigest())
        self.assertEqual(result["mod_sha256"], hashlib.sha256(b"test binary").hexdigest())
        self.assertEqual([r["elapsed_ms"] for r in result["samples"]], [4, 5, 6, 7, 8, 9])
        self.assertEqual(result["median_ms"], {"npm": 5.5, "baseline": 7, "mod": 7})
        self.assertEqual(result["median_mod_minus_baseline"], {"elapsed_ms": 0, "max_rss_bytes": 0})
        self.assertEqual(self.seed.read_bytes(), b"original")

    def test_paired_deltas_use_within_round_differences(self):
        # The difference of the medians here is -8 ms. The median of
        # the three paired differences is 1 ms.
        times = iter([1, 1, 1, 1, 1, 2, 1, 110, 100, 1, 10, 1])

        def measure(command, **options):
            self.measure(command, **options)
            return json.dumps({"elapsed_ms": next(times), "max_rss_bytes": 1024 if command[2] == self.mod else 2048})

        with patch("subprocess.check_output", measure):
            result = self.replay(3, baseline=self.base)
        self.assertEqual(result["median_mod_minus_baseline"], {"elapsed_ms": 1, "max_rss_bytes": -1024})

    def test_paired_npm_time_and_peak_memory_exclude_warmup_and_follow_runner_order(self):
        # npm/mod, mod/npm, npm/mod. Subtracting independent medians
        # would yield -8 ms and +8 KiB instead of +1 ms and -1 KiB.
        times = iter([900, 1, 1, 2, 110, 100, 10, 1])

        def measure(command, **options):
            self.measure(command, **options)
            elapsed = next(times)
            return json.dumps({"elapsed_ms": elapsed, "max_rss_bytes": (1000 - elapsed) * 1024})

        with patch("subprocess.check_output", measure):
            result = self.replay(3)
        self.assertEqual(result["median_mod_minus_npm"], {"elapsed_ms": 1, "max_rss_bytes": -1024})

    def test_paired_io_counters_keep_platform_units_and_exclude_warmup(self):
        counts = iter([900, 1, 1, 2, 110, 100, 10, 1])

        def measure(command, **options):
            sample = json.loads(self.measure(command, **options))
            n = next(counts)
            return json.dumps(dict(sample, read_operations=0, write_operations=n,
                                   read_bytes=0, write_bytes=n * 512))

        with patch("subprocess.check_output", measure):
            result = self.replay(3)
        for sample in result["samples"]:
            self.assertEqual(sample["write_minus_module_bytes"], sample["write_bytes"] - 13)
        changes = result["median_mod_minus_npm"]
        self.assertEqual(changes["write_operations"], 1)
        self.assertEqual(changes["write_bytes"], 512)
        self.assertEqual(changes["read_bytes"], 0)
        self.assertNotIn("block_outputs", changes)

        rows = [dict(pair=1, runner=name, elapsed_ms=1, max_rss_bytes=1,
                     block_inputs=0, block_outputs=blocks) for name, blocks in [("mod", 2), ("npm", 5)]]
        changes = bench["paired_changes"](rows, 1, "npm")
        self.assertEqual(changes["block_outputs"], -3)
        self.assertNotIn("write_bytes", changes)
        for invalid in (True, -1, 1.5, None):
            rows[0]["block_outputs"] = invalid
            with self.assertRaisesRegex(ValueError, "block_outputs"):
                bench["paired_changes"](rows, 1, "npm")
        del rows[0]["block_outputs"]
        with self.assertRaisesRegex(ValueError, "block_outputs"):
            bench["paired_changes"](rows, 1, "npm")

    def test_paired_baseline_drift_and_unsafe_modes_are_rejected(self):
        def drift(command, **options):
            output = self.measure(command, **options)
            if command[2] == self.base and len(self.calls) > 3:
                (options["cwd"] / bench["TREE"]["HIDDEN"]).write_bytes(b"changed")
            return output

        with patch("subprocess.check_output", drift):
            with self.assertRaisesRegex(ValueError, "offline mode"):
                self.replay(baseline=self.base, cold=True)
            with self.assertRaisesRegex(ValueError, "separate baseline"):
                self.replay(baseline=self.mod)
            self.assertFalse(self.calls)
            with self.assertRaisesRegex(ValueError, "baseline pair 1: 1 mismatches"):
                self.replay(baseline=self.base)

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
            return b'{"elapsed_ms":1,"max_rss_bytes":1024}'

        with patch("subprocess.check_output", measure):
            result = self.replay(cold=True)
        self.assertFalse(result["offline"])
        self.assertTrue(result["validation_offline"])
        self.assertEqual(result["cache_state"], "empty")
        self.assertEqual(len(caches), 4)
        self.assertEqual(result["median_mod_minus_npm"], {"elapsed_ms": 0, "max_rss_bytes": 0})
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

    def test_checkout_timeout_is_scoped_and_preserves_helper_cleanup(self):
        for platform in ("linux", "darwin", "win32"):
            with patch.object(sys, "platform", platform):
                self.assertEqual(bench["install_timeout"]("typicode/lowdb"), 180)
                self.assertEqual(bench["install_timeout"]("actions/checkout"),
                                 300 if platform == "win32" else 180)
        state = bench["isolated"](self.root / "sample", self.seed.parent)
        project = self.root / "trial"
        project.mkdir()
        failure = subprocess.TimeoutExpired("npm", 300)
        with patch("subprocess.check_output", side_effect=failure) as measure:
            with self.assertRaises(subprocess.TimeoutExpired):
                bench["trial"](["node", self.npm], self.inputs, state, project, timeout=300)
        measure.assert_called_once()
        self.assertEqual(measure.call_args.args[0][2:5], ["--timeout=300", "node", self.npm])
        self.assertEqual(measure.call_args.kwargs["timeout"], 315)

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
        sample, tree = bench["trial"]([sys.executable, "-c", stub], self.inputs, state, project, timeout=300)
        self.assertIn("elapsed_ms", sample)
        self.assertIn("max_rss_bytes", sample)
        rows = [dict(sample, pair=1, runner=name) for name in ("mod", "npm")]
        changes = bench["paired_changes"](rows, 1, "npm")
        counter = "write_operations" if sys.platform == "win32" else "block_outputs"
        self.assertEqual(changes[counter], 0)
        self.assertIn("node_modules/.package-lock.json", tree)

    def test_bun_uses_one_online_prime_then_private_offline_rotations(self):
        bun = self.root / "bun"
        bun.write_bytes(b"test bun")
        phases = []

        def measure(command, **kwargs):
            if command == [bun, "--version"]:
                return "1.5.0\n"
            if command[2] != bun:
                return self.measure(command, **kwargs)
            env, cwd = kwargs["env"], kwargs["cwd"]
            self.assertTrue(set(("install", "--ignore-scripts", "--no-save", "--cache-dir")) <= set(command))
            offline = "--offline" in command
            self.assertEqual(env["npm_config_offline"], "true" if offline else "false")
            self.assertNotIn("NPM_TOKEN", env)
            if offline:
                self.assertNotIn("HTTPS_PROXY", env)
            cache = Path(command[command.index("--cache-dir") + 1])
            self.assertNotEqual(cache, self.cache)
            marker = cache / "bun-private-seed"
            self.assertEqual(marker.exists(), offline)
            marker.touch()
            phases.append((offline, "--backend=copyfile" in command))
            self.calls.append("bun")
            (cwd / "node_modules/dep").mkdir(parents=True)
            (cwd / "node_modules/dep/index.js").write_bytes(b"fixture")
            return json.dumps({"elapsed_ms": 8, "max_rss_bytes": 900}).encode()

        def replace_during_prime(command, **kwargs):
            output = measure(command, **kwargs)
            if command[2] == bun:
                replacement = bun.with_suffix(".new")
                replacement.write_bytes(bun.read_bytes())
                os.replace(replacement, bun)
            return output

        with patch("subprocess.check_output", side_effect=replace_during_prime):
            with self.assertRaisesRegex(ValueError, "executable changed"):
                self.replay(1, prime_bun=bun)
        phases.clear()
        self.calls.clear()

        with patch("subprocess.check_output", side_effect=measure):
            result = self.replay(3, prime_bun=bun)
        self.assertEqual(phases, [(False, False)] + [(True, False)] * 4)
        self.assertEqual([r["runner"] for r in result["samples"]],
                         ["npm", "mod", "bun", "mod", "bun", "npm", "bun", "npm", "mod"])
        self.assertTrue(all(r["npm_hidden_lock"] == (r["runner"] != "bun") for r in result["samples"]))
        self.assertEqual(result["common_payload_entries"], 2)
        self.assertEqual(len(result["common_payload_sha256"]), 64)
        self.assertEqual(result["bun_unmeasured_registry_primes"], 1)
        self.assertEqual(result["bun_version"], "1.5.0")
        self.assertEqual(result["bun_sha256"], hashlib.sha256(b"test bun").hexdigest())
        self.assertIn("median_mod_minus_bun", result)
        self.assertEqual(self.seed.read_bytes(), b"original")
        with patch("subprocess.check_output") as child:
            for kwargs in ({"cold": True}, {"baseline": self.base}):
                with self.assertRaisesRegex(ValueError, "offline measured"):
                    self.replay(prime_bun=bun, **kwargs)
            child.assert_not_called()

        if sys.platform == "linux":
            phases.clear()
            with patch("subprocess.check_output", side_effect=measure):
                copy = self.replay(4, prime_bun=bun, bun_copy_control=True)
            self.assertEqual(phases.count((False, False)), 1)
            self.assertEqual(phases.count((True, False)), 5)
            self.assertEqual(phases.count((True, True)), 5)
            self.assertEqual(len(phases), 11)
            for runner in ("npm", "mod", "bun", "bun-copy"):
                rows = [r for r in copy["samples"] if r["runner"] == runner]
                self.assertEqual(len(rows), 4)
                self.assertTrue(all(r["cache_links"] == dict(
                    files=1, bytes=7, shared_files=0, shared_bytes=0) for r in rows))
            self.assertEqual(copy["median_bun_default_minus_copy"]["elapsed_ms"], 0)

    def test_timing_replay_uses_fresh_logs_and_does_not_sum_overlapping_timers(self):
        seen = []
        def measure(command, **kwargs):
            log = Path(command[command.index("--logs-dir") + 1])
            self.assertIn("--timing", command)
            self.assertTrue(log.is_dir())
            self.assertNotIn(log, seen)
            self.assertFalse(log.is_relative_to(kwargs["cwd"]))
            self.assertFalse(log.is_relative_to(Path(command[command.index("--cache") + 1])))
            seen.append(log)
            name = "npm" if command[2] == "node" else "mod"
            timers = {"command:ci": 100, "reify": 88, "reifyNode:private/path": 6}
            if name == "npm" or len(seen) != 5:
                timers["reify:unpack"] = 70
            (log / "run-timing.json").write_text(json.dumps({"timers": timers}))
            return self.measure(command, **kwargs)
        with patch("subprocess.check_output", side_effect=measure):
            r = self.replay(2, phase_timing=True)
        self.assertEqual(len(seen), 6)
        self.assertTrue(all(row["npm_hidden_lock"] is True for row in r["samples"]))
        self.assertTrue(all(not d.exists() for d in seen))
        self.assertEqual(r["median_phase_ms"]["npm"], {"command:ci":100, "reify":88, "reify:unpack":70})
        self.assertEqual(r["median_phase_ms"]["mod"], {"command:ci":100, "reify":88})
        for row in r["samples"]:
            self.assertNotIn("reifyNode:private/path", row["phase_ms"])

    def test_instrumented_trials_refuse_ambiguous_or_invalid_phase_receipts(self):
        log = self.root / "logs"
        log.mkdir()
        with self.assertRaisesRegex(ValueError, "found 0"):
            bench["phase_times"](log)
        report = log / "one-timing.json"
        for bad in ({}, {"timers":{"reify": 4}}, {"timers":{"command:ci": True}},
                    {"timers":{"command:ci": -1}}, {"timers":{"command:ci": 10, "reify": "7"}}):
            report.write_text(json.dumps(bad))
            with self.assertRaises(ValueError):
                bench["phase_times"](log)
        (log / "two-timing.json").touch()
        with self.assertRaisesRegex(ValueError, "found 2"):
            bench["phase_times"](log)
        for other in (dict(cold=True), dict(prime_bun=self.mod)):
            with self.assertRaisesRegex(ValueError, "offline npm-compatible"):
                self.replay(phase_timing=True, **other)

    def test_copy_control_requires_linux_and_an_explicit_bun(self):
        with self.assertRaisesRegex(ValueError, "Linux and --prime-bun"):
            self.replay(bun_copy_control=True)
        with patch.object(sys, "platform", "darwin"):
            with self.assertRaisesRegex(ValueError, "Linux and --prime-bun"):
                self.replay(prime_bun=self.mod, bun_copy_control=True)

    @unittest.skipUnless(sys.platform == "linux", "inode comparison uses Linux fixtures")
    def test_cache_links_count_file_identity_not_content_or_symlink_target(self):
        project = self.root / "identity"
        files = project / "node_modules/p"
        files.mkdir(parents=True)
        seed = self.cache / "expanded"
        seed.write_bytes(b"x")
        os.link(seed, files / "linked")
        (files / "copied").write_bytes(b"x")
        (files / "empty").touch()
        (files / "pointer").symlink_to(seed)
        (self.cache / "back").symlink_to(project, target_is_directory=True)
        (project / bench["TREE"]["HIDDEN"]).write_bytes(b"private")
        entries = {"node_modules/p/" + n: ("100644", "") for n in ("linked", "copied", "empty")}
        entries["node_modules/p/pointer"] = ("120777", "")
        entries[bench["TREE"]["HIDDEN"]] = ("100644", "")
        self.assertEqual(bench["cache_links"](self.cache, project, entries),
                         dict(files=3, bytes=2, shared_files=1, shared_bytes=1))

    def test_bun_seed_and_replay_may_omit_only_private_lock(self):
        hidden = bench["TREE"]["HIDDEN"]
        ref = {"package.json": (1,"manifest"), "package-lock.json": (1,"lock"),
               "node_modules/pkg/index.js": (1,"payload"), hidden: (1,"private")}
        no_hidden = {k:v for k,v in ref.items() if k != hidden}
        for stage in ("online-prime", 0, 1):
            bench["compare_entries"]("bun", stage, ref, no_hidden)
            for changed in ("package.json", "package-lock.json", "node_modules/pkg/index.js", hidden):
                with self.subTest(stage=stage, changed=changed), self.assertRaisesRegex(ValueError, "mismatches"):
                    bench["compare_entries"]("bun", stage, ref, {**no_hidden, changed:(1,"changed")})
            with self.assertRaisesRegex(ValueError, "mismatches"):
                bench["compare_entries"]("mod", stage, ref, no_hidden)

    def test_never_retries_offline_failure(self):
        miss = subprocess.CalledProcessError(1, "npm ci --offline")
        with patch("subprocess.check_output", side_effect=miss) as measure:
            with self.assertRaises(subprocess.CalledProcessError):
                self.replay()
        self.assertEqual(measure.call_count, 1)


if __name__ == "__main__":
    unittest.main()
