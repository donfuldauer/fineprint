# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Tests for the `main-status` job of .github/workflows/ci.yml (REQ-NFR-011).

The real `run:` script is extracted from the workflow and run with a stub `gh`
that records its calls, from the repository root (the step uses
scripts/main_ci.py). Needs bash and jq; no network.

Run: python3 -m unittest discover -s scripts/tests -v
"""
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import textwrap
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
WORKFLOW = ROOT / ".github" / "workflows" / "ci.yml"
REPO = "owner/repo"
RUN_URL = "https://example.invalid/runs/1"
SHA = "0123abc"
EVENT = "push"
LIST_CALL = ["api", f"repos/{REPO}/issues?labels=ci:main-broken&state=open&per_page=100",
             "--jq", ".[].number"]

STUB = """\
import json, os, sys
args = sys.argv[1:]
with open(os.environ["GH_CALLS"], "a") as log:
    log.write(json.dumps(args) + "\\n")
if len(args) > 1 and args[1].startswith("repos/" + os.environ["REPO"] + "/issues?"):
    sys.stdout.write(os.environ["GH_OPEN"])
"""


def workflow_text():
    return WORKFLOW.read_text(encoding="utf-8")


def job_ids():
    jobs = workflow_text().split("\njobs:\n", 1)[1]
    return re.findall(r"^  ([A-Za-z0-9_-]+):[ \t]*$", jobs, re.M)


def main_status_job():
    rest = workflow_text().split("\n  main-status:\n", 1)[1]
    return re.split(r"^  [A-Za-z0-9_-]+:[ \t]*$", rest, maxsplit=1, flags=re.M)[0]


def run_script():
    lines = main_status_job().splitlines()
    start = next(i for i, line in enumerate(lines) if line.strip() == "run: |")
    indent = len(lines[start]) - len(lines[start].lstrip())
    body = []
    for line in lines[start + 1:]:
        if line.strip() and len(line) - len(line.lstrip()) <= indent:
            break
        body.append(line)
    return textwrap.dedent("\n".join(body)) + "\n"


def needs(**overrides):
    """All needed jobs `success`; `golden_native="x"` overrides `golden-native`."""
    results = {j: {"result": "success", "outputs": {}} for j in job_ids() if j != "main-status"}
    for key, value in overrides.items():
        job = key.replace("_", "-")
        assert job in results, job
        results[job]["result"] = value
    return results


def passed_writes(number):
    return [
        ["api", f"repos/{REPO}/issues/{number}/comments", "-f",
         f"body=CI passed on main at {SHA}: {RUN_URL}"],
        ["api", "-X", "PATCH", f"repos/{REPO}/issues/{number}", "-f", "state=closed",
         "-f", "state_reason=completed"],
    ]


def broken_writes(number):
    label = ["api", f"repos/{REPO}/labels", "-f", "name=ci:main-broken", "-f", "color=B60205",
             "-f", "description=CI fails on main; fix before starting new work"]
    message = f"CI failed on main at {SHA} ({EVENT}): {RUN_URL}"
    if number is not None:
        return [label, ["api", f"repos/{REPO}/issues/{number}/comments", "-f", f"body={message}"]]
    body = (message + "\n\nPull requests run Windows and macOS tests and the differential check "
            'only when their inputs change (docs/DECISIONS.md "CI \u2014 PR tiers"), so this '
            "break can be from any commit since the last green run on main. Fix it before "
            "starting new work; a passing run on main closes this issue.")
    return [label, ["api", f"repos/{REPO}/issues", "-f", "title=CI failing on main",
                    "-f", f"body={body}", "-f", "labels[]=ci:main-broken"]]


class MainStatusScript(unittest.TestCase):
    """REQ-NFR-011: the three verdicts of `main-status`."""

    def run_step(self, needs_text, number):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = pathlib.Path(tmp)
            gh = tmp / "gh"
            gh.write_text(f"#!{sys.executable}\n{STUB}", encoding="utf-8")
            gh.chmod(0o755)
            script = tmp / "step.sh"
            script.write_text(run_script(), encoding="utf-8")
            calls = tmp / "calls"
            env = dict(os.environ,
                       PATH=f"{tmp}{os.pathsep}{os.environ['PATH']}",
                       GH_TOKEN="dummy", REPO=REPO, NEEDS=needs_text, RUN_URL=RUN_URL,
                       SHA=SHA, EVENT=EVENT, GH_CALLS=str(calls),
                       GH_OPEN="" if number is None else f"{number}\n")
            done = subprocess.run(
                ["bash", "--noprofile", "--norc", "-eo", "pipefail", str(script)],
                env=env, cwd=ROOT, capture_output=True, text=True, timeout=60)
            recorded = []
            if calls.exists():
                recorded = [json.loads(line) for line in calls.read_text().splitlines()]
        return done, [c for c in recorded if c != LIST_CALL]

    def check(self, results, expected):
        for number in (376, None):
            with self.subTest(open_issue=number):
                done, writes = self.run_step(json.dumps(results, indent=2), number)
                self.assertEqual(done.returncode, 0, done.stderr)
                self.assertEqual(writes, expected(number))
        return done

    def check_broken(self, results):
        self.check(results, broken_writes)

    def check_incomplete(self, results, *named):
        done = self.check(results, lambda number: [])
        notices = [l for l in done.stdout.splitlines() if l.startswith("::notice::")]
        self.assertEqual(len(notices), 1, done.stdout)
        listed = notices[0].split("Not successful: ", 1)[1]
        self.assertEqual(listed.split(", "), list(named))

    def test_all_success_passes(self):
        """REQ-NFR-011 case a."""
        self.check(needs(), lambda n: [] if n is None else passed_writes(n))

    def test_one_failure_is_broken(self):
        """REQ-NFR-011 case b."""
        self.check_broken(needs(clippy="failure"))

    def test_abandoned_native_and_failed_golden_is_incomplete(self):
        """REQ-NFR-011 case c."""
        self.check_incomplete(needs(golden_native="abandoned", golden="failure"),
                              "golden-native: abandoned", "golden: failure")

    def test_abandoned_demo_is_incomplete(self):
        """REQ-NFR-011 case d."""
        self.check_incomplete(needs(dotnet_demo="abandoned"), "dotnet-demo: abandoned")

    def test_cancelled_is_incomplete(self):
        """REQ-NFR-011 case e."""
        self.check_incomplete(needs(test="cancelled"), "test: cancelled")

    def test_skipped_is_incomplete(self):
        """REQ-NFR-011 case f."""
        self.check_incomplete(needs(dotnet_pack="skipped"), "dotnet-pack: skipped")

    def test_golden_failure_with_green_inputs_is_broken(self):
        """REQ-NFR-011 case g."""
        self.check_broken(needs(golden="failure"))

    def test_golden_failure_with_failed_input_is_broken(self):
        """REQ-NFR-011 case h."""
        for job in ("golden_corpus", "golden_native", "wasm"):
            with self.subTest(job=job):
                self.check_broken(needs(golden="failure", **{job: "failure"}))

    def test_excused_golden_does_not_hide_another_failure(self):
        """REQ-NFR-011 case i."""
        self.check_broken(needs(golden_native="abandoned", golden="failure", fmt="failure"))

    def test_golden_with_absent_input_is_not_excused(self):
        """REQ-NFR-011: an input missing from NEEDS never excuses `golden`."""
        results = needs(golden_native="abandoned", golden="failure")
        del results["wasm"]
        self.check_broken(results)

    def test_unreadable_needs_fails_closed(self):
        """REQ-NFR-011 case j."""
        for text in ("", "not json", "{}", "null", "[]", '{"fmt": "success"}', "{} {}"):
            for number in (376, None):
                with self.subTest(needs=text, open_issue=number):
                    done, writes = self.run_step(text, number)
                    self.assertNotEqual(done.returncode, 0)
                    self.assertEqual(writes, [])
                    self.assertNotIn("CI passed", done.stdout)

    def test_unknown_or_missing_result_is_incomplete(self):
        """REQ-NFR-011 case k."""
        self.check_incomplete(needs(fmt="neutral"), "fmt: neutral")
        results = needs()
        del results["fmt"]["result"]
        self.check_incomplete(results, "fmt: no result")


class MainStatusWiring(unittest.TestCase):
    """REQ-NFR-011: how ci.yml wires the `main-status` job."""

    def test_needs_every_other_job(self):
        """REQ-NFR-011."""
        line = re.search(r"^    needs: \[(.*)\]$", main_status_job(), re.M)
        self.assertIsNotNone(line)
        listed = sorted(name.strip() for name in line[1].split(","))
        self.assertEqual(listed, sorted(j for j in job_ids() if j != "main-status"))

    def test_env_permissions_and_checkout(self):
        """REQ-NFR-011."""
        job = main_status_job()
        self.assertIn("          NEEDS: ${{ toJSON(needs) }}\n", job)
        self.assertIn("    permissions:\n      contents: read\n      issues: write\n    steps:\n"
                      "      - uses: actions/checkout@v4.2.2\n        with:\n"
                      "          persist-credentials: false\n      - name: ", job)
        self.assertEqual(job.count("uses:"), 1)
        self.assertEqual(job.count("permissions:"), 1)
        self.assertNotIn("${{", run_script())


if __name__ == "__main__":
    unittest.main()
