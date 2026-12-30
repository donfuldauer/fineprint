# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Tests for the coverage check of the `dotnet` job (REQ-NFR-011).

Run: python3 -m unittest discover -s scripts/tests -v
"""
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "dotnet_coverage.py"
WORKFLOW = ROOT / ".github" / "workflows" / "ci.yml"
PROJECT = ROOT / "bindings" / "dotnet" / "FinePrint.Tests" / "FinePrint.Tests.csproj"
CORE = "FinePrint.Core"


def report(covered, lines, *assemblies):
    packages = "".join(f'<package name="{name}"><classes /></package>' for name in assemblies)
    return (f'<?xml version="1.0" encoding="utf-8"?>\n<coverage line-rate="0" version="1.9" '
            f'lines-covered="{covered}" lines-valid="{lines}"><packages>{packages}</packages>'
            "</coverage>")


class DotnetCoverage(unittest.TestCase):
    def check(self, *reports):
        with tempfile.TemporaryDirectory() as folder:
            for index, text in enumerate(reports):
                # The collector writes each report into a directory with a random name.
                run = pathlib.Path(folder, f"run-{index}")
                run.mkdir()
                (run / "coverage.cobertura.xml").write_text(text, encoding="utf-8")
            return subprocess.run([sys.executable, str(SCRIPT), folder, CORE, "75"],
                                  capture_output=True, text=True)

    def assert_lost(self, result, reason):
        self.assertEqual(result.returncode, 1)
        self.assertIn(reason, result.stderr)
        self.assertIn("lost coverage data", result.stderr)

    def test_enough_coverage_passes(self):
        for covered in (75, 95, 100):
            result = self.check(report(covered, 100, CORE))
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn(f"{covered}.00%", result.stdout)

    def test_low_coverage_fails_without_rounding_up(self):
        result = self.check(report(74999, 100000, CORE))
        self.assertEqual(result.returncode, 1)
        self.assertIn("below 75%", result.stderr)
        self.assertNotIn("lost", result.stderr)

    def test_a_report_without_hits_is_lost_data(self):
        self.assert_lost(self.check(report(0, 400, CORE)), "no hit in the 400 lines")
        self.assert_lost(self.check(report(0, 0, CORE)), "no hit")

    def test_a_missing_or_second_report_is_lost_data(self):
        self.assert_lost(self.check(), "found 0")
        good = report(90, 100, CORE)
        self.assert_lost(self.check(good, good), "found 2")

    def test_another_assembly_or_none_is_lost_data(self):
        self.assert_lost(self.check(report(90, 100)), "covers []")
        self.assert_lost(self.check(report(90, 100, "Other")), "expected only FinePrint.Core")
        self.assert_lost(self.check(report(90, 100, CORE, "Other")), "Other")

    def test_an_unreadable_report_is_lost_data(self):
        for text in ("", "<coverage", "<coverage />", report("many", 100, CORE)):
            self.assert_lost(self.check(text), "unreadable")

    def test_the_job_uses_the_collector_and_this_check(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        self.assertIn('--collect "XPlat Code Coverage"', workflow)
        results = re.findall(r"--results-directory (\S+)", workflow)
        self.assertEqual(len(results), 1)
        self.assertIn(f"scripts/dotnet_coverage.py {results[0]} {CORE} 75", workflow)
        project = PROJECT.read_text(encoding="utf-8")
        self.assertIn('"coverlet.collector"', project)
        self.assertNotIn("coverlet.msbuild", project + workflow)


if __name__ == "__main__":
    unittest.main()
