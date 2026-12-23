# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Tests for `scripts/main_ci.py` and .github/workflows/rerun-main.yml (REQ-NFR-011).

The script runs with a stub `gh` that records its calls and serves fixtures; its answers can
change once the delay (0 here) has passed. No network, no sleeping.

Run: python3 -m unittest discover -s scripts/tests -v
"""
import copy
import importlib.util
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "main_ci.py"
CI = ROOT / ".github" / "workflows" / "ci.yml"
RERUN = ROOT / ".github" / "workflows" / "rerun-main.yml"
REPO = "owner/repo"
RUN_ID = 4242
RUN_NUMBER = 50
WORKFLOW_ID = 7
SHA = "a" * 40
OTHER_SHA = "b" * 40
POST = ["api", "-X", "POST", f"repos/{REPO}/actions/runs/{RUN_ID}/rerun-failed-jobs"]

spec = importlib.util.spec_from_file_location("main_ci", SCRIPT)
main_ci = importlib.util.module_from_spec(spec)
spec.loader.exec_module(main_ci)

# The second read of the run starts the "after" answers.
STUB = """\
import json, os, re, sys
from urllib.parse import parse_qs, urlsplit
args = sys.argv[1:]
with open(os.environ["GH_CALLS"], "a+") as log:
    log.write(json.dumps(args) + "\\n")
    log.seek(0)
    calls = [json.loads(line) for line in log]
base = "repos/%s/" % os.environ["REPO"]
run = base + "actions/runs/" + os.environ["RUN_ID"]
answers = json.load(open(os.environ["GH_ANSWERS"]))
url = urlsplit(args[-1])
phase = "after" if calls.count(["api", run]) > 1 else "before"
if args[:3] == ["api", "-X", "POST"]:
    kind = "post"
elif args == ["api", run]:
    kind = "run"
elif url.path == run + "/jobs" and "filter=latest" in url.query:
    kind = "jobs"
elif args == ["api", base + "git/ref/heads/main"]:
    kind = "ref"
elif re.fullmatch(re.escape(base) + r"actions/workflows/7/runs", url.path):
    kind = "workflow_runs"
else:
    sys.exit("unexpected call: %r" % args)
answer = answers[phase][kind]
if "stderr" in answer:
    sys.stdout.write(answer["stdout"])
    sys.stderr.write(answer["stderr"])
    sys.exit(1)
if "raw" in answer:
    sys.stdout.write(answer["raw"])
    sys.exit(0)
body = answer["body"]
if kind in ("jobs", "workflow_runs") and isinstance(body.get(kind), list):
    query = parse_qs(url.query)
    size, page = int(query["per_page"][0]), int(query["page"][0])
    body = dict(body, **{kind: body[kind][(page - 1) * size:page * size]})
print(json.dumps(body))
"""


def ci_jobs():
    """Map each job id of ci.yml to its display name."""
    text = CI.read_text(encoding="utf-8").split("\njobs:\n", 1)[1]
    parts = re.split(r"^  ([A-Za-z0-9_-]+):[ \t]*$", text, flags=re.M)
    found = {}
    for name, block in zip(parts[1::2], parts[2::2]):
        display = re.search(r"^    name: (.+)$", block, re.M)
        found[name] = display[1].strip() if display else name
    return found


def job(name, result="success"):
    """One entry of the jobs API, shaped as the live API reports that result."""
    conclusion, steps, runner = {
        "abandoned": ("cancelled", [], 0),
        "skipped": ("skipped", [], None),
    }.get(result, (result, [{"name": "a step"}], 1000))
    return {"name": name, "status": "completed", "conclusion": conclusion, "steps": steps,
            "runner_id": runner, "run_attempt": 1}


def jobs_for(**overrides):
    """One job per ci.yml job, `success` unless overridden (`golden_native="abandoned"`)."""
    results = dict.fromkeys(ci_jobs(), "success")
    for key, value in overrides.items():
        assert key.replace("_", "-") in results, key
        results[key.replace("_", "-")] = value
    names = ci_jobs()
    return [job(names[name], result) for name, result in results.items()]


def run_object(**overrides):
    return dict({"id": RUN_ID, "event": "push", "head_branch": "main", "head_sha": SHA,
                 "head_repository": {"full_name": REPO}, "status": "completed",
                 "conclusion": "failure", "run_attempt": 1, "run_number": RUN_NUMBER,
                 "workflow_id": WORKFLOW_ID}, **overrides)


def answers_for(jobs, run=None, main=SHA, others=()):
    """The stub's answers: this run and an older one are always listed."""
    run = run or run_object()
    for number, entry in enumerate(jobs):
        entry.setdefault("id", 1000 + number)
    runs = [*others, run_object(), run_object(id=1, run_number=RUN_NUMBER - 1)]
    return {
        "run": {"body": run},
        "jobs": {"body": {"total_count": len(jobs), "jobs": jobs}},
        "ref": {"body": {"ref": "refs/heads/main", "object": {"sha": main, "type": "commit"}}},
        "workflow_runs": {"body": {"total_count": len(runs), "workflow_runs": runs}},
        "post": {"body": {}},
    }


SHORTAGE = {"golden_native": "abandoned", "golden": "failure"}


class RerunCase(unittest.TestCase):
    def run_script(self, before, after=None, **env):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = pathlib.Path(tmp)
            stub = tmp / "gh"
            stub.write_text(f"#!{sys.executable}\n{STUB}", encoding="utf-8")
            stub.chmod(0o755)
            (tmp / "answers").write_text(json.dumps({"before": before, "after": after or before}))
            calls = tmp / "calls"
            settings = dict(os.environ, PATH=f"{tmp}{os.pathsep}{os.environ['PATH']}",
                            GH_TOKEN="dummy", REPO=REPO, RUN_ID=str(RUN_ID),
                            RERUN_DELAY_SECONDS="0", GH_CALLS=str(calls),
                            GH_ANSWERS=str(tmp / "answers"))
            settings.update(env)
            done = subprocess.run([sys.executable, str(SCRIPT), "rerun"], env=settings, cwd=ROOT,
                                  capture_output=True, text=True, timeout=60)
            recorded = []
            if calls.exists():
                recorded = [json.loads(line) for line in calls.read_text().splitlines()]
        return done, recorded

    def posts(self, calls):
        """Every call that is not a plain GET of one path."""
        return [call for call in calls if len(call) != 2]

    def notice(self, done):
        lines = [line for line in done.stdout.splitlines() if line.startswith("::")]
        self.assertEqual(len(lines), 1, done.stdout + done.stderr)
        self.assertTrue(lines[0].startswith("::notice::"), lines[0])
        return lines[0]

    def assert_rerun(self, before, after=None, **env):
        done, calls = self.run_script(before, after, **env)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(self.posts(calls), [POST], done.stdout)
        self.assertEqual(calls[-1], POST)
        self.assertIn("Re-running the failed jobs", self.notice(done))
        return calls

    def assert_stop(self, reason, before, after=None, **env):
        done, calls = self.run_script(before, after, **env)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(self.posts(calls), [])
        self.assertIn("No automatic re-run: ", self.notice(done))
        self.assertIn(reason, self.notice(done))
        return calls


class ResultSets(RerunCase):
    """REQ-NFR-011: which job results are a runner shortage."""

    def test_req_nfr_011_all_success(self):
        self.assert_stop("the run is passed", answers_for(jobs_for()))

    def test_req_nfr_011_one_real_failure(self):
        self.assert_stop("the run is broken", answers_for(jobs_for(clippy="failure")))

    def test_req_nfr_011_abandoned_native_and_failed_golden(self):
        self.assert_rerun(answers_for(jobs_for(**SHORTAGE)))

    def test_req_nfr_011_abandoned_demo_only(self):
        self.assert_rerun(answers_for(jobs_for(dotnet_demo="abandoned")))

    def test_req_nfr_011_cancelled_after_starting(self):
        self.assert_stop("not the only cause", answers_for(jobs_for(test="cancelled")))
        self.assert_stop("not the only cause",
                         answers_for(jobs_for(test="cancelled", **SHORTAGE)))

    def test_req_nfr_011_skipped_without_abandoned(self):
        self.assert_stop("no job was left without a runner",
                         answers_for(jobs_for(dotnet_pack="skipped")))

    def test_req_nfr_011_timed_out(self):
        self.assert_stop("not the only cause", answers_for(jobs_for(test="timed_out")))
        self.assert_stop("not the only cause",
                         answers_for(jobs_for(test="timed_out", **SHORTAGE)))

    def test_req_nfr_011_real_failure_mixed_with_shortage(self):
        self.assert_stop("the run is broken", answers_for(jobs_for(fmt="failure", **SHORTAGE)))

    def test_req_nfr_011_golden_failure_with_failed_input(self):
        self.assert_stop("the run is broken", answers_for(
            jobs_for(golden="failure", wasm="failure", golden_native="abandoned")))

    def test_req_nfr_011_golden_failure_with_green_inputs(self):
        self.assert_stop("the run is broken", answers_for(
            jobs_for(golden="failure", c_demo="abandoned")))

    def test_req_nfr_011_shape_of_run_51361783594(self):
        """REQ-NFR-011: five macOS jobs without a runner, three skipped jobs and `golden`."""
        systems = ("ubuntu-latest", "windows-latest", "macos-latest")
        short = {"c-demo (macos-latest)", "dotnet (osx-arm64)", "test (macos-latest)",
                 "c-abi (macos-latest)", "golden-native (macos-latest)"}
        names = ["changes", "guards", "req-coverage", "pzl (ubuntu-latest)", "golden-corpus",
                 "differential (ubuntu-latest)", "fmt (ubuntu-latest)", "clippy (ubuntu-latest)",
                 "web-demo (Chromium, Firefox, WebKit)", "bench (ubuntu-latest)",
                 "wasm (Node.js, Chromium, Firefox, WebKit)", "main-status"]
        names += [f"{name} ({system})" for system in systems
                  for name in ("c-abi", "test", "cli-demo", "c-demo", "golden-native")]
        names += [f"dotnet ({rid})" for rid in ("linux-x64", "win-x64", "osx-arm64")]
        jobs = [job(name, "abandoned" if name in short else "success") for name in names]
        jobs += [job(name, "skipped") for name in (
            "dotnet-pack", "dotnet-demo (${{ matrix.os }})", "dotnet-install (${{ matrix.os }})")]
        jobs.append(job("golden", "failure"))
        self.assertEqual(len(jobs), 34)
        self.assert_rerun(answers_for(jobs, run_object(event="schedule")))

    def test_req_nfr_011_shape_of_run_50309689781(self):
        """REQ-NFR-011: one macOS `dotnet-demo` leg without a runner, everything else green."""
        jobs = [entry for entry in jobs_for() if not entry["name"].startswith("dotnet-demo")]
        jobs += [job("dotnet-demo (ubuntu-latest)"), job("dotnet-demo (windows-latest)"),
                 job("dotnet-demo (macos-latest)", "abandoned")]
        self.assert_rerun(answers_for(jobs, run_object(event="schedule")))

    def test_req_nfr_011_no_leg_hides_behind_an_abandoned_leg(self):
        for result, reason in (("failure", "broken"), ("cancelled", "not the only cause"),
                               ("timed_out", "not the only cause")):
            for order in (1, -1):
                with self.subTest(result=result, order=order):
                    jobs = [entry for entry in jobs_for() if not entry["name"].startswith("test")]
                    jobs += [job("test (windows-latest)", result),
                             job("test (macos-latest)", "abandoned")][::order]
                    self.assert_stop(reason, answers_for(jobs))

    def test_req_nfr_011_matrix_precedence(self):
        order = main_ci.PRECEDENCE
        self.assertEqual(order, ("failure", "unknown", "cancelled", "abandoned", "skipped",
                                 "success"))
        for i, strong in enumerate(order):
            for weak in order[i:]:
                for pair in ((strong, weak), (weak, strong)):
                    jobs = [job(f"test ({leg})", leg) for leg in pair]
                    self.assertEqual(main_ci.reduce_jobs(jobs), {"test": strong}, pair)

    def test_req_nfr_011_single_job_results(self):
        cases = [
            ({"status": "in_progress"}, "unknown"), ({"conclusion": None}, "unknown"),
            ({"conclusion": "neutral"}, "unknown"), ({"steps": None}, "unknown"),
            ({"runner_id": None}, "unknown"), ({"runner_id": False}, "unknown"),
            ({"runner_id": 5}, "cancelled"), ({"steps": [{}]}, "cancelled"), ({}, "abandoned"),
        ]
        for change, expected in cases:
            with self.subTest(change=change):
                entry = dict(job("test", "abandoned"), **change)
                self.assertEqual(main_ci.job_result(entry), expected)
        for field in ("status", "conclusion", "steps", "runner_id"):
            with self.subTest(missing=field):
                entry = job("test", "abandoned")
                del entry[field]
                self.assertEqual(main_ci.job_result(entry), "unknown")

    def test_req_nfr_011_verdict_and_rerun_agree(self):
        """REQ-NFR-011: both subcommands judge the same results alike."""
        sets = [
            ({}, "passed", False), ({"clippy": "failure"}, "broken", False),
            (SHORTAGE, "incomplete", True), ({"dotnet_demo": "abandoned"}, "incomplete", True),
            ({"test": "cancelled"}, "incomplete", False),
            ({"dotnet_pack": "skipped"}, "incomplete", False),
            ({"golden": "failure"}, "broken", False),
            ({"golden": "failure", "wasm": "failure"}, "broken", False),
            (dict(SHORTAGE, fmt="failure"), "broken", False),
        ]
        for overrides, expected, rerun in sets:
            with self.subTest(results=overrides):
                jobs = jobs_for(**overrides)
                needs = {name: {"result": result}
                         for name, result in main_ci.reduce_jobs(jobs).items()}
                done = subprocess.run([sys.executable, str(SCRIPT), "verdict"], text=True,
                                      input=json.dumps(needs), capture_output=True, timeout=60)
                self.assertEqual((done.returncode, done.stdout), (0, expected + "\n"))
                if rerun:
                    self.assert_rerun(answers_for(jobs))
                elif expected == "incomplete":
                    self.assert_stop("Not successful: ", answers_for(jobs))
                else:
                    self.assert_stop(f"the run is {expected}", answers_for(jobs))

    def test_req_nfr_011_verdict_fails_closed(self):
        for data in (b"", b"  ", b"not json", b"{} {}", b'{"a": {}} {"a": {}}', b"[]", b"null",
                     b"{}", b'{"fmt": "success"}', b"\xff\xfe\x00", b"[" * 100000):
            with self.subTest(data=data[:20]):
                done = subprocess.run([sys.executable, str(SCRIPT), "verdict"], input=data,
                                      capture_output=True, timeout=60)
                self.assertNotEqual(done.returncode, 0)
                self.assertEqual(done.stdout, b"")


class Bounds(RerunCase):
    """REQ-NFR-011: which runs qualify, how often and for how long."""

    def setUp(self):
        self.good = answers_for(jobs_for(**SHORTAGE))

    def with_run(self, **overrides):
        return dict(self.good, run={"body": run_object(**overrides)})

    def test_req_nfr_011_attempt_limit(self):
        self.assert_rerun(self.with_run(run_attempt=2))
        for attempt in (3, 4):
            with self.subTest(attempt=attempt):
                self.assert_stop("limit of 3 attempts is reached",
                                 self.with_run(run_attempt=attempt))

    def test_req_nfr_011_every_trusted_event(self):
        for event in ("push", "schedule", "workflow_dispatch"):
            with self.subTest(event=event):
                self.assert_rerun(self.with_run(event=event))

    def test_req_nfr_011_runs_that_never_qualify(self):
        cases = [
            ("event", {"event": "pull_request"}), ("event", {"event": "pull_request_target"}),
            ("repository", {"head_repository": {"full_name": "fork/repo"}}),
            ("repository", {"head_repository": None}),
            ("conclusion", {"conclusion": "cancelled"}), ("conclusion", {"conclusion": "success"}),
            ("branch", {"head_branch": "topic"}),
            ("status", {"status": "in_progress", "conclusion": None}),
        ]
        for field, change in cases:
            with self.subTest(change=change):
                calls = self.assert_stop(f"the run's {field} is", self.with_run(**change))
                self.assertEqual(len(calls), 1)

    def test_req_nfr_011_main_moved_on(self):
        self.assert_stop("main has moved on",
                         answers_for(jobs_for(**SHORTAGE), main=OTHER_SHA))

    def test_req_nfr_011_newer_run(self):
        jobs = jobs_for(**SHORTAGE)
        for event in ("push", "schedule", "workflow_dispatch"):
            with self.subTest(event=event):
                newer = run_object(id=9, event=event, run_number=RUN_NUMBER + 1)
                self.assert_stop("a newer CI run on main exists",
                                 answers_for(jobs, others=[newer]))

    def test_req_nfr_011_newer_run_beyond_the_first_page(self):
        pulls = [run_object(id=100 + n, event="pull_request", run_number=RUN_NUMBER + 200 - n)
                 for n in range(120)]
        jobs = jobs_for(**SHORTAGE)
        self.assert_rerun(answers_for(jobs, others=pulls))
        newer = run_object(id=9, run_number=RUN_NUMBER + 1)
        self.assert_stop("a newer CI run on main exists",
                         answers_for(jobs, others=[*pulls, newer]))

    def test_req_nfr_011_run_absent_from_the_list(self):
        self.good["workflow_runs"] = {"body": {"total_count": 0, "workflow_runs": []}}
        self.assert_stop("could not establish", self.good)

    def test_req_nfr_011_state_changed_during_the_delay(self):
        jobs = jobs_for(**SHORTAGE)
        newer = run_object(id=9, run_number=RUN_NUMBER + 1)
        cases = [
            ("main has moved on", answers_for(jobs, main=OTHER_SHA)),
            ("a newer CI run on main exists", answers_for(jobs, others=[newer])),
            ("run_attempt changed", self.with_run(run_attempt=2)),
            ("the run's status is", self.with_run(status="queued", conclusion=None)),
            ("the run's conclusion is", self.with_run(conclusion="success")),
            ("could not read", dict(self.good, ref={"stdout": "", "stderr": "gh: HTTP 502"})),
        ]
        for reason, after in cases:
            with self.subTest(reason=reason):
                calls = self.assert_stop(reason, self.good, after)
                self.assertEqual(calls.count(["api", f"repos/{REPO}/actions/runs/{RUN_ID}"]), 2)

    def test_req_nfr_011_default_delay_sits_between_the_checks(self):
        """REQ-NFR-011: 30 minutes when no delay is set (the sleep is replaced)."""
        self.assertEqual((main_ci.MAX_ATTEMPTS, main_ci.DEFAULT_DELAY_SECONDS), (3, 1800))
        events = []

        def fake_gh(*args):
            events.append(args[-1].split("?")[0].rsplit("/", 1)[-1])
            kind = {str(RUN_ID): "run", "jobs": "jobs", "main": "ref", "runs": "workflow_runs",
                    "rerun-failed-jobs": "post"}[events[-1]]
            body = json.dumps(self.good[kind]["body"]).encode()
            return subprocess.CompletedProcess(args, 0, body, b"")

        env = {"REPO": REPO, "RUN_ID": str(RUN_ID)}
        with mock.patch.object(main_ci, "gh", fake_gh), \
                mock.patch.object(main_ci.time, "sleep", events.append), \
                mock.patch.dict(os.environ, env, clear=True), \
                mock.patch("builtins.print"):
            self.assertEqual(main_ci.main(["rerun"]), 0)
        run = str(RUN_ID)
        self.assertEqual(events, [run, "jobs", "main", "runs", 1800, run, "main", "runs",
                                  "rerun-failed-jobs"])

    def test_req_nfr_011_invalid_settings(self):
        for delay in ("", "-1", "1.5", "soon", " 5", "1_0", "nan", "\u0663"):
            with self.subTest(delay=delay):
                calls = self.assert_stop("RERUN_DELAY_SECONDS", self.good,
                                         RERUN_DELAY_SECONDS=delay)
                self.assertEqual(calls, [])
        self.assert_stop("RUN_ID", self.good, RUN_ID="1/../2")
        self.assert_stop("REPO", self.good, REPO="")


class ApiFailures(RerunCase):
    """REQ-NFR-011: unreadable data never re-runs; a refused request is shown."""

    def setUp(self):
        self.good = answers_for(jobs_for(**SHORTAGE))

    def test_req_nfr_011_unreadable_answers(self):
        broken = [{"raw": ""}, {"raw": "<html>"}, {"raw": "[]"}, {"raw": "null"}, {"raw": "{}"},
                  {"raw": "{} {}"}, {"stdout": "{}", "stderr": "gh: Server Error (HTTP 502)\n"}]
        for kind in ("run", "jobs", "ref", "workflow_runs"):
            for answer in broken:
                with self.subTest(kind=kind, answer=answer):
                    self.assert_stop("", dict(self.good, **{kind: answer}))

    def test_req_nfr_011_missing_or_mistyped_run_fields(self):
        for field in run_object():
            for value in (None, "x\ny", [], {}, True):
                with self.subTest(field=field, value=value):
                    run = run_object(**{field: value})
                    if value is None:
                        del run[field]
                    self.assert_stop("", dict(self.good, run={"body": run}))

    def test_req_nfr_011_malformed_lists(self):
        for key in ("jobs", "workflow_runs"):
            for change in ({key: None}, {key: {}}, {key: ["x"]}, {"total_count": "3"},
                           {"total_count": None}):
                with self.subTest(key=key, change=change):
                    answers = copy.deepcopy(self.good)
                    answers[key]["body"].update(change)
                    self.assert_stop("no readable", answers)
        for change in ({"run_number": "51"}, {"event": None}, {"head_branch": None},
                       {"workflow_id": None}):
            with self.subTest(change=change):
                self.assert_stop("unreadable entry", answers_for(
                    jobs_for(**SHORTAGE), others=[run_object(**change)]))
        answers = copy.deepcopy(self.good)
        answers["ref"]["body"]["object"] = {"sha": None}
        self.assert_stop("no readable head commit", answers)

    def test_req_nfr_011_malformed_job(self):
        for change, reason in (({"name": None}, "no readable name"), ({"name": ""}, "name"),
                               ({"id": None}, "distinct jobs"), ({"steps": None}, "only cause"),
                               ({"status": "in_progress"}, "only cause"),
                               ({"conclusion": ["x"]}, "only cause")):
            with self.subTest(change=change):
                answers = copy.deepcopy(self.good)
                answers["jobs"]["body"]["jobs"].append(
                    dict(job("extra", "abandoned"), id=5) | change)
                answers["jobs"]["body"]["total_count"] += 1
                self.assert_stop(reason, answers)

    def test_req_nfr_011_job_count(self):
        for delta in (1, -1):
            with self.subTest(delta=delta):
                answers = copy.deepcopy(self.good)
                answers["jobs"]["body"]["total_count"] += delta
                self.assert_stop("distinct jobs", answers)
        self.assert_stop("distinct jobs", answers_for([]))
        answers = copy.deepcopy(self.good)
        answers["jobs"]["body"]["jobs"].append(answers["jobs"]["body"]["jobs"][0])
        self.assert_stop("distinct jobs", answers)
        repeated = jobs_for(**SHORTAGE)
        repeated[0]["id"] = repeated[1]["id"] = 5
        self.assert_stop("distinct jobs", answers_for(repeated))

    def test_req_nfr_011_jobs_beyond_the_first_page(self):
        legs = [job(f"test ({n})") for n in range(150)]
        jobs = legs + jobs_for(**SHORTAGE)
        calls = self.assert_rerun(answers_for(jobs))
        pages = [call[1] for call in calls if "/jobs?" in call[1]]
        path = f"repos/{REPO}/actions/runs/{RUN_ID}/jobs?filter=latest&per_page=100&page="
        self.assertEqual(pages, [path + "1", path + "2"])
        self.assert_stop("the run is broken", answers_for(jobs + [job("late", "failure")]))

    def test_req_nfr_011_notice_stays_on_one_line(self):
        for text in ("x\n::error::y", "x\r::error::y", "x%0Ay", "\ud800"):
            with self.subTest(text=text):
                done, calls = self.run_script(
                    dict(self.good, run={"body": run_object(event=text)}))
                self.assertEqual((done.returncode, self.posts(calls)), (0, []))
                self.assertNotIn("%0A", self.notice(done))

    def test_req_nfr_011_refused_request(self):
        body = '{\n  "message": "Must have admin rights",\n  "status": "403"\n}'
        error = "gh: Must have admin rights (HTTP 403)"
        done, calls = self.run_script(
            dict(self.good, post={"stdout": body, "stderr": error + "\n"}))
        self.assertNotEqual(done.returncode, 0)
        self.assertEqual(self.posts(calls), [POST])
        self.assertIn("::error::", done.stdout)
        self.assertIn(error, done.stdout)
        self.assertIn(body, done.stdout)
        self.assertNotIn("::notice::", done.stdout)


class Workflows(unittest.TestCase):
    """REQ-NFR-011: static checks on rerun-main.yml and ci.yml."""

    def setUp(self):
        text = RERUN.read_text(encoding="utf-8")
        self.text = "\n".join(line for line in text.splitlines()
                              if not line.lstrip().startswith("#")) + "\n"

    def test_req_nfr_011_triggers(self):
        block = self.text.split("\non:\n", 1)[1].split("\npermissions:", 1)[0]
        self.assertEqual(block, "  workflow_run:\n    workflows: [CI]\n    types: [completed]\n"
                                "    branches: [main]\n")
        self.assertIn("\nname: CI\n", CI.read_text(encoding="utf-8"))

    def test_req_nfr_011_permissions(self):
        self.assertIn("\npermissions: {}\n", self.text)
        self.assertEqual(self.text.count("permissions:"), 2)
        self.assertIn("    permissions:\n      actions: write\n      contents: read\n    steps:\n",
                      self.text)
        for workflow in RERUN.parent.glob("*.yml"):
            if workflow != RERUN:
                text = workflow.read_text(encoding="utf-8")
                self.assertIsNone(re.search(r"^\s*actions:\s*write|write-all", text, re.M),
                                  workflow.name)

    def test_req_nfr_011_job_condition(self):
        condition = " ".join(self.text.split("    if: >-\n", 1)[1]
                             .split("    runs-on: ubuntu-latest\n", 1)[0].split())
        run = "github.event.workflow_run."
        self.assertEqual(condition, (
            f"{run}conclusion == 'failure' && ({run}event == 'push' || {run}event == 'schedule' "
            f"|| {run}event == 'workflow_dispatch') && {run}head_branch == 'main' && "
            f"{run}head_repository.full_name == github.repository"))
        self.assertEqual(self.text.count("runs-on:"), 1)
        self.assertIn("    timeout-minutes: 45\n", self.text)

    def test_req_nfr_011_checkout_and_run_step(self):
        self.assertEqual(re.findall(r"uses: (.*)", self.text), ["actions/checkout@v4.2.2"])
        self.assertIn("        with:\n          ref: ${{ github.sha }}\n"
                      "          persist-credentials: false\n", self.text)
        self.assertNotIn("head_sha", self.text)
        self.assertEqual(re.findall(r"run: (.*)", self.text), ["python3 scripts/main_ci.py rerun"])
        env = self.text.split("        env:\n", 1)[1].split("        run:", 1)[0]
        self.assertEqual(re.findall(r"^ +(\w+):", env, re.M),
                         ["GH_TOKEN", "REPO", "RUN_ID", "RERUN_DELAY_SECONDS"])
        self.assertIn('RERUN_DELAY_SECONDS: "1800"\n', env)

    def test_req_nfr_011_main_status_uses_the_shared_verdict(self):
        status = CI.read_text(encoding="utf-8").split("\n  main-status:\n", 1)[1]
        script = status.split("        run: |\n", 1)[1]
        self.assertIn('verdict=$(python3 scripts/main_ci.py verdict <<<"$NEEDS")\n', script)
        self.assertNotIn("${{", script)

    def test_req_nfr_011_display_names_reduce_to_job_ids(self):
        jobs = ci_jobs()
        self.assertIn("golden-native", jobs)
        for name, display in jobs.items():
            with self.subTest(job=name):
                self.assertEqual(main_ci.job_id(display), name)


if __name__ == "__main__":
    unittest.main()
