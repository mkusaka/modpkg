"""Synthetic strace parser tests. No tracing privileges or network needed."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest


bench = runpy.run_path(str(Path(__file__).with_name("bench-syscalls.py")))
parse_summary = bench["parse_summary"]
collect = bench["collect"]

SAMPLE = """\
% time     seconds  usecs/call     calls    errors syscall
------ ----------- ----------- --------- --------- ----------------
 70.00    0.000070          10         7         2 openat
 20.00    0.000020           4         5           newfstatat
 10.00    0.000010          10         1         1 access
------ ----------- ----------- --------- --------- ----------------
100.00    0.000100           7        13         3 total
"""
ZERO = """\
% time  seconds  usecs/call  calls  errors syscall
------ -------- ------------ ------ ------ ----------------
  0.00 0.000000            0      1        execve
  0.00 0.000000            0     19        statx
------ -------- ------------ ------ ------ ----------------
100.00 0.000000                  20        total
"""


class SummaryTests(unittest.TestCase):
    def test_path_metadata_families(self):
        count = bench["metadata_count"]
        for name in ("stat", "stat64", "lstat", "lstat64", "statx", "newfstatat",
                     "fstatat64", "access", "faccessat", "faccessat2"):
            with self.subTest(name=name):
                sample = parse_summary(ZERO.replace("statx", name))
                self.assertEqual(count(sample, "calls"), 19)
                self.assertEqual(count(sample, "errors"), 0)
        for name in ("fstat", "openat", "openat2", "readlink", "mkdir"):
            self.assertEqual(count(parse_summary(ZERO.replace("statx", name)), "calls"), 0)

    def test_blank_errors(self):
        self.assertEqual(parse_summary(SAMPLE), {
            "calls": 13, "errors": 3,
            "syscalls": {
                "openat": {"calls": 7, "errors": 2},
                "newfstatat": {"calls": 5, "errors": 0},
                "access": {"calls": 1, "errors": 1},
            },
        })

    def test_variant_totals(self):
        for total in ("20", "20 0", "0 20", "0 20 0"):
            with self.subTest(total=total):
                parsed = parse_summary(ZERO.replace("20        total", total + " total"))
                self.assertEqual(parsed["calls"], 20)
                self.assertEqual(parsed["errors"], 0)
        self.assertEqual(parse_summary(SAMPLE.replace("7        13", "13"))["errors"], 3)

    def test_reject_bad_or_incomplete_reports(self):
        for text in (
            "", "strace: unavailable", SAMPLE.split("100.00")[0],
            SAMPLE.replace("13         3 total", "14 3 total"),
            SAMPLE.replace("13         3 total", "13 0 total"),
            SAMPLE.replace("openat", "access"),
            SAMPLE.replace("2 openat", "9 openat"),
            SAMPLE.replace("5           newfstatat", "-5 newfstatat"),
            SAMPLE + "unexpected data\n",
        ):
            with self.subTest(text=text), self.assertRaises(ValueError):
                parse_summary(text)

    def test_rotated_benchmark_groups(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            report = []
            for cli in ("mod-serial", "mod"):
                for warm in (True, False):
                    group = "warm" if warm else "cold"
                    for i, summary in enumerate((SAMPLE, ZERO)):
                        (directory / f"{cli}.{group}.{i}").write_text(summary, encoding="ascii")
                    count = 0 if warm else 3
                    report.append(json.dumps(dict(platform="linux", cli=cli, warm=warm,
                                                  packages=12, unique=3, extra_files=4,
                                                  file_bytes=4096, requests=[count, count],
                                                  median_ms=9999, samples_ms=[9998, 10000])))
            results = collect("\n".join(report), directory, 2)
            self.assertEqual(len(results), 4)
            for result in results:
                self.assertEqual(result["median_calls"], 16.5)
                self.assertEqual(result["median_errors"], 1.5)
                self.assertEqual(result["median_metadata_calls"], 12.5)
                self.assertEqual(result["median_metadata_errors"], 0.5)
                self.assertEqual(result["samples"][0], parse_summary(SAMPLE))
                self.assertNotIn("median_ms", result)
                self.assertNotIn("samples_ms", result)
            with self.assertRaises(ValueError):
                collect("\n".join(report[:-1]), directory, 2)
            with self.assertRaises(ValueError):
                collect("\n".join(report + report), directory, 2)
            (directory / "unexpected").touch()
            with self.assertRaises(ValueError):
                collect("\n".join(report), directory, 2)


if __name__ == "__main__":
    unittest.main()
