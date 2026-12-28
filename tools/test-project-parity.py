"""Regressions for project outputs not covered by the node_modules snapshot."""
from pathlib import Path
import runpy
import tempfile
import unittest

parity = runpy.run_path(str(Path(__file__).with_name("project-parity.py")))


class LifecycleOutputTests(unittest.TestCase):
    def test_checkout_diagnostics_hide_configuration_values(self):
        explain = parity["scratch_difference"]
        def group(role="config", mode="0o100600", digest="private", count=1):
            return {("fixture", ((role, mode, digest),)): count}
        self.assertIsNone(explain(group(), group()))
        for change, reason in [(group(count=2), "bundle counts"),
                               (group(role="key"), "file roles or pairing"),
                               (group(mode="0o100644"), "file modes"),
                               (group(digest="other"), "file contents or pairing")]:
            self.assertEqual(explain(group(), change), "fixture differs in " + reason)

    def test_checkout_only_normalizes_new_uuid_names_and_preserves_pairs(self):
        folder = "__test__/_temp/git-auth-helper/example/runner-temp/"
        a, b, c = (f"00000000-0000-4000-8000-{n:012}" for n in range(3))
        before = {folder + c: ("0o100644", "expected")}

        def groups(first, second, *, hosts="one", other="two", mode="0o100600"):
            exact = {**before, folder + "fixed": ("0o100600", "one"),
                     folder + c + "_known_hosts": ("0o120777", "link"),
                     "lib/" + a: ("0o100644", "other")}
            files = {**exact, folder + first: (mode, "key1"),
                     folder + first + "_known_hosts": ("0o100644", hosts),
                     folder + second: ("0o100600", "key2"),
                     folder + second + "_known_hosts": ("0o100644", other),
                     folder + "git-credentials-" + first + ".config": (mode, "config")}
            result = parity["checkout_scratch"](files, before)
            self.assertEqual(files, exact)
            return result

        expected = groups(a, b)
        self.assertEqual(expected, groups(b, a))
        self.assertNotEqual(expected, groups(b, a, hosts="two", other="one"))
        self.assertNotEqual(expected, groups(b, a, mode="0o100644"))

    def test_checkout_compares_temporary_home_and_config_together(self):
        base = "__test__/_temp/git-auth-helper/configureGlobalAuth/runner-temp/"

        def snapshot(n, data="same", mode="0o40700"):
            home = base + f"00000000-0000-4000-8000-{n:012}"
            entries = {home: (mode, None), home + "/.gitconfig": ("0o100600", data),
                       home + "/other": ("0o100600", "unexpected")}
            result = parity["checkout_scratch"](entries, {})
            self.assertEqual(list(entries), [home + "/other"])
            return result

        self.assertEqual(snapshot(1), snapshot(2))
        self.assertNotEqual(snapshot(1), snapshot(2, "changed"))
        self.assertNotEqual(snapshot(1), snapshot(2, mode="0o40755"))

    def test_checkout_home_references_a_new_regular_config_in_the_same_fixture(self):
        def compare(n, initial="", extra="", target=None, payload=b"fixture"):
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp).resolve()
                parent = root / "__test__/_temp/git-auth-helper/configureGlobalAuth/runner-temp"
                home = parent / f"00000000-0000-4000-8000-{n:012}"
                home.mkdir(parents=True)
                config = parent / f"git-credentials-00000000-0000-4000-8000-{n+1:012}.config"
                config.write_bytes(payload)
                include = target or config
                (home / ".gitconfig").write_bytes(f"{initial}include.path {include}{extra}".encode())
                entries = parity["project_files"](root)
                return parity["checkout_scratch"](entries, {}, root)

        for first in ("", "value-from-global-config\n"):
            expected = compare(1, first)
            self.assertEqual(expected, compare(3, first))
            self.assertNotEqual(expected, compare(3, first, "\nother 1"))
            self.assertNotEqual(expected, compare(3, first, payload=b"changed"))
        with self.assertRaisesRegex(ValueError, "Unexpected checkout include"):
            compare(1, target="/outside/git-credentials-00000000-0000-4000-8000-000000000002.config")
        with self.assertRaisesRegex(ValueError, "exactly one"):
            compare(1, extra="\ninclude.path other")

    def test_lowdb_requires_distinct_passing_names_and_complete_totals(self):
        parse = parity["lowdb_results"]
        cases = [f"✔ case ({i}) (1.23ms)" for i in range(27)]
        totals = "ℹ tests 27\nℹ suites 0\nℹ pass 27\nℹ fail 0\nℹ cancelled 0\nℹ skipped 0\nℹ todo 0"
        report = "\n".join([*cases, totals])
        reordered = "\n".join([*reversed(cases), totals]).replace("1.23ms", "700ms")
        self.assertEqual(parse(report), parse(reordered))
        self.assertNotEqual(parse(report), parse(report.replace("case (0)", "other")))
        for broken in (report.replace(cases[0], cases[1]), report.replace("skipped 0", "skipped 1"),
                       report.replace(cases[0], ""), report + "\nℹ tests 27"):
            with self.assertRaises(ValueError):
                parse(broken)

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
