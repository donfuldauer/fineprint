#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Judge a CI run on `main`, and re-run it after a runner shortage (REQ-NFR-011).

Usage:
  python3 scripts/main_ci.py verdict < needs.json
      Reads the workflow's `needs` object and prints `broken`, `passed` or `incomplete`.
      Unreadable input exits non-zero and prints no verdict. Used by job `main-status` of ci.yml.
  python3 scripts/main_ci.py rerun
      Re-runs the failed jobs of run RUN_ID of REPO when jobs without a runner are the only cause.
      Used by rerun-main.yml. Reads GitHub with the `gh` CLI (GH_TOKEN) and waits
      RERUN_DELAY_SECONDS (default 1800) first. Every doubt means no re-run: it prints one notice
      and exits 0. Only a refused re-run request exits non-zero.

See docs/DECISIONS.md "#378 — main-status verdicts and runner shortages".
"""
import json
import os
import re
import subprocess
import sys
import time

GOLDEN_INPUTS = ("golden-corpus", "golden-native", "wasm")
EVENTS = ("push", "schedule", "workflow_dispatch")
MAX_ATTEMPTS = 3
DEFAULT_DELAY_SECONDS = 1800
PER_PAGE = 100
MAX_PAGES = 50
GH_TIMEOUT_SECONDS = 120
# When the matrix legs of one job differ, the first of these that occurs is the job's result.
PRECEDENCE = ("failure", "unknown", "cancelled", "abandoned", "skipped", "success")


class Stop(Exception):
    """A reason not to re-run."""


def verdict(results):
    """Return `broken`, `passed` or `incomplete` for a non-empty map of job id to result."""
    if not results:
        raise ValueError("no job results")
    excused = (all(job in results for job in GOLDEN_INPUTS)
               and all(results[job] != "failure" for job in GOLDEN_INPUTS)
               and any(results[job] != "success" for job in GOLDEN_INPUTS))
    if any(result == "failure" and not (job == "golden" and excused)
           for job, result in results.items()):
        return "broken"
    if all(result == "success" for result in results.values()):
        return "passed"
    return "incomplete"


def read_needs(data):
    """Parse the workflow's `needs` JSON into a map of job id to result (None when missing)."""
    needs = json.loads(data.decode("utf-8"))
    if (not isinstance(needs, dict) or not needs
            or not all(isinstance(job, dict) for job in needs.values())):
        raise ValueError("not a non-empty object of job objects")
    return {job: entry.get("result") for job, entry in needs.items()}


def job_id(name):
    """Return the job id of a display name: `test (macos-latest)` is a leg of `test`."""
    return name.split(" (", 1)[0]


def is_int(value):
    return type(value) is int  # bool is a subclass of int


def job_result(job):
    """Return the result of one job of the jobs API; `unknown` when it cannot be told."""
    if job.get("status") != "completed":
        return "unknown"
    conclusion = job.get("conclusion")
    if conclusion in ("success", "skipped", "failure"):
        return conclusion
    if conclusion == "cancelled":
        steps, runner = job.get("steps"), job.get("runner_id")
        if not isinstance(steps, list) or not is_int(runner):
            return "unknown"
        return "abandoned" if not steps and runner == 0 else "cancelled"
    return "unknown"


def reduce_jobs(jobs):
    """Combine the jobs of a run, matrix legs included, into a map of job id to result."""
    legs = {}
    for job in jobs:
        name = job.get("name")
        if not isinstance(name, str) or not job_id(name):
            raise Stop("a job has no readable name")
        legs.setdefault(job_id(name), []).append(job_result(job))
    return {job: min(found, key=PRECEDENCE.index) for job, found in legs.items()}


def check_shortage(results):
    """Stop unless jobs that got no runner are the only cause of the failed run."""
    outcome = verdict(results)
    others = {job: result for job, result in results.items() if result != "success"}
    listed = ", ".join(f"{job}: {result}" for job, result in others.items()) or "none"
    if outcome != "incomplete":
        raise Stop(f"the run is {outcome}, not short of runners. Not successful: {listed}")
    # An `incomplete` verdict means that a `golden` failure is excused.
    if any(result not in ("abandoned", "skipped") and (job, result) != ("golden", "failure")
           for job, result in others.items()):
        raise Stop(f"a runner shortage is not the only cause. Not successful: {listed}")
    if "abandoned" not in others.values():
        raise Stop(f"no job was left without a runner. Not successful: {listed}")


def gh(*args):
    return subprocess.run(["gh", "api", *args], stdin=subprocess.DEVNULL, capture_output=True,
                          timeout=GH_TIMEOUT_SECONDS)


def read(path):
    """GET one API object."""
    try:
        done = gh(path)
    except (OSError, subprocess.TimeoutExpired) as error:
        raise Stop(f"could not read {path}: {error}") from None
    if done.returncode != 0:
        raise Stop(f"could not read {path}: {done.stderr.decode('utf-8', 'replace')}")
    try:
        value = json.loads(done.stdout.decode("utf-8"))
    except (ValueError, RecursionError) as error:
        raise Stop(f"{path} is not JSON: {error}") from None
    if not isinstance(value, dict):
        raise Stop(f"{path} is not a JSON object")
    return value


def read_page(path, key, page):
    """GET one page of a list; return its entries and the total count."""
    joiner = "&" if "?" in path else "?"
    data = read(f"{path}{joiner}per_page={PER_PAGE}&page={page}")
    entries, total = data.get(key), data.get("total_count")
    if (not isinstance(entries, list) or not is_int(total)
            or not all(isinstance(entry, dict) for entry in entries)):
        raise Stop(f"{path} has no readable {key} list")
    return entries, total


def read_run(repo, run_id):
    """Read the run and stop unless it is a completed, failed run on this repository's main."""
    run = read(f"repos/{repo}/actions/runs/{run_id}")
    source = run.get("head_repository")
    expected = (
        ("id", run.get("id"), (int(run_id),)),
        ("event", run.get("event"), EVENTS),
        ("branch", run.get("head_branch"), ("main",)),
        ("repository", source.get("full_name") if isinstance(source, dict) else None, (repo,)),
        ("status", run.get("status"), ("completed",)),
        ("conclusion", run.get("conclusion"), ("failure",)),
    )
    for field, value, allowed in expected:
        if value not in allowed:
            raise Stop(f"the run's {field} is {value}, not {' or '.join(map(str, allowed))}")
    for field in ("run_attempt", "run_number", "workflow_id"):
        if not is_int(run.get(field)) or run[field] < 1:
            raise Stop(f"the run has no readable {field}")
    if not isinstance(run.get("head_sha"), str) or not run["head_sha"]:
        raise Stop("the run has no readable head_sha")
    return run


def read_jobs(repo, run_id):
    """Read every job of the run's latest attempt."""
    path = f"repos/{repo}/actions/runs/{run_id}/jobs?filter=latest"
    jobs = []
    for page in range(1, MAX_PAGES + 1):
        entries, total = read_page(path, "jobs", page)
        jobs += entries
        if not entries or len(jobs) >= total:
            break
    ids = {job["id"] for job in jobs if is_int(job.get("id"))}
    if not jobs or len(jobs) != total or len(ids) != total:
        raise Stop(f"read {len(ids)} distinct jobs in {len(jobs)} entries, expected {total}")
    return jobs


def check_newest(repo, run):
    """Stop unless the run is the newest CI run on main and tests main's newest commit."""
    ref = read(f"repos/{repo}/git/ref/heads/main")
    target = ref.get("object")
    head = target.get("sha") if isinstance(target, dict) else None
    if not isinstance(head, str) or not head:
        raise Stop("main has no readable head commit")
    if head != run["head_sha"]:
        raise Stop(f"main has moved on to {head}")
    path = f"repos/{repo}/actions/workflows/{run['workflow_id']}/runs?branch=main"
    for page in range(1, MAX_PAGES + 1):
        entries, _ = read_page(path, "workflow_runs", page)
        for entry in entries:
            if (not is_int(entry.get("run_number")) or not is_int(entry.get("workflow_id"))
                    or not isinstance(entry.get("event"), str)
                    or not isinstance(entry.get("head_branch"), str)):
                raise Stop("the list of CI runs has an unreadable entry")
            if (entry["run_number"] > run["run_number"] and entry["event"] != "pull_request"
                    and entry["head_branch"] == "main"
                    and entry["workflow_id"] == run["workflow_id"]):
                raise Stop(f"a newer CI run on main exists (number {entry['run_number']})")
        if any(entry["run_number"] <= run["run_number"] for entry in entries):
            return
        if not entries:
            break
    raise Stop("could not establish that this is the newest CI run on main")


def read_settings(env):
    """Return the repository, the run id and the delay in seconds."""
    repo, run_id = env.get("REPO", ""), env.get("RUN_ID", "")
    delay = env.get("RERUN_DELAY_SECONDS", str(DEFAULT_DELAY_SECONDS))
    if not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repo):
        raise Stop("REPO is not owner/name")
    if not re.fullmatch(r"[0-9]{1,18}", run_id):
        raise Stop("RUN_ID is not a number")
    if not re.fullmatch(r"[0-9]{1,6}", delay):
        raise Stop("RERUN_DELAY_SECONDS is not a whole number of seconds")
    return repo, run_id, int(delay)


def check_rerun(env):
    """Return the repository and run id to re-run, after the delay; stop in every other case."""
    repo, run_id, delay = read_settings(env)
    run = read_run(repo, run_id)
    check_shortage(reduce_jobs(read_jobs(repo, run_id)))
    attempt = run["run_attempt"]
    if attempt >= MAX_ATTEMPTS:
        raise Stop(f"attempt {attempt} was short of runners too and the limit of {MAX_ATTEMPTS} "
                   "attempts is reached")
    check_newest(repo, run)
    print(f"Runner shortage in attempt {attempt}; waiting {delay} seconds.", flush=True)
    time.sleep(delay)
    again = read_run(repo, run_id)
    for field in ("run_attempt", "head_sha", "run_number", "workflow_id"):
        if again[field] != run[field]:
            raise Stop(f"the run's {field} changed during the delay")
    check_newest(repo, run)
    return repo, run_id


def annotation(kind, text):
    """Print one workflow annotation; the text cannot start a second line or command."""
    text = " ".join(text.split()).replace("%", "%25").encode("utf-8", "replace").decode("utf-8")
    print(f"::{kind}::{text}", flush=True)


def command_rerun():
    try:
        repo, run_id = check_rerun(os.environ)
    except Stop as reason:
        annotation("notice", f"No automatic re-run: {reason}")
        return 0
    try:
        done = gh("-X", "POST", f"repos/{repo}/actions/runs/{run_id}/rerun-failed-jobs")
    except (OSError, subprocess.TimeoutExpired) as error:
        annotation("error", f"The re-run request for run {run_id} failed: {error}")
        return 1
    if done.returncode != 0:
        annotation("error", f"GitHub refused to re-run the failed jobs of run {run_id}")
        print(done.stderr.decode("utf-8", "replace"))
        print(done.stdout.decode("utf-8", "replace"), flush=True)
        return 1
    annotation("notice", f"Re-running the failed jobs of run {run_id} after a runner shortage")
    return 0


def command_verdict():
    try:
        print(verdict(read_needs(sys.stdin.buffer.read())))
    except (ValueError, RecursionError) as error:
        print(f"main_ci.py: cannot read the job results: {error}", file=sys.stderr)
        return 1
    return 0


def main(argv):
    commands = {"verdict": command_verdict, "rerun": command_rerun}
    if len(argv) != 1 or argv[0] not in commands:
        print("usage: main_ci.py verdict|rerun", file=sys.stderr)
        return 2
    return commands[argv[0]]()


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
