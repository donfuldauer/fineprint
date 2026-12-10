#!/usr/bin/env bash
# Wait, in the background, for a pull request to need the Orchestrator again; print one summary
# line and exit. Agents run it with their harness's background runner (Claude Code: Bash
# `run_in_background`), so the session is re-invoked when it exits. This is the wake-up for
# outcomes that PR-activity subscriptions do not deliver: CI turning green (subscriptions report
# failures and comments only) and CodeRabbit staying silent (DECISIONS.md "Process — PR wait
# watcher"). It is never run in the foreground.
#
# Usage:
#   scripts/pr-wait.sh ci <pr> [max-minutes]       # every check run on the head has finished
#   scripts/pr-wait.sh review <pr> [max-minutes]   # `coderabbitai` reviewed or commented on the head
#
# Arm `ci` right after `POST actions/runs/<id>/rerun-failed-jobs` with PR_WAIT_AFTER_RERUN=1: a CI
# run that is still marked completed when the watcher starts then counts only once a newer attempt
# of it has finished, so the watcher never reports the superseded attempt.
#
# Also exits when the PR is merged or closed, when its head commit changes (a push restarts CI),
# or after max-minutes (default: ci 110, review 15). The last line is always one of:
#   PR_WAIT ci green|red|timeout|head-moved|closed|merged pr=<n> sha=<sha> [failed=<names>]
#   PR_WAIT review reviewed|timeout|head-moved|closed|merged pr=<n> sha=<sha>
# A failed GitHub API call is retried on the next poll; it never ends the wait.
set -u

MODE=${1:-}
PR=${2:-}
case "$MODE" in
  ci) MAX=${3:-110} ;;
  review) MAX=${3:-15} ;;
  *) echo "usage: $0 ci|review <pr> [max-minutes]" >&2; exit 2 ;;
esac
case "$PR" in
  '' | *[!0-9]*) echo "usage: $0 ci|review <pr> [max-minutes]" >&2; exit 2 ;;
esac
case "$MAX" in
  '' | *[!0-9]*) echo "max-minutes must be a whole number" >&2; exit 2 ;;
esac

REPO=${FINEPRINT_REPO:-donfuldauer/fineprint}
POLL=${PR_WAIT_POLL_SECONDS:-60}
START=$(date +%s)
START_ISO=$(date -u +%Y-%m-%dT%H:%M:%SZ)
AFTER_RERUN=${PR_WAIT_AFTER_RERUN:-0}
STALE_ATTEMPT=""

pr_field() { gh api "repos/$REPO/pulls/$PR" --jq "$1" 2>/dev/null; }

SHA=""
until [ -n "$SHA" ]; do
  SHA=$(pr_field .head.sha)
  [ -n "$SHA" ] || sleep "$POLL"
done

finish() { echo "PR_WAIT $MODE $1 pr=$PR sha=$SHA${2:+ $2}"; exit 0; }

# Every check run on the head (explicit pages, never --paginate) as "status conclusion name" lines.
check_runs() {
  local page=1 out n
  while :; do
    out=$(gh api "repos/$REPO/commits/$SHA/check-runs?per_page=100&page=$page" \
      --jq '.check_runs[] | "\(.status) \(.conclusion) \(.name)"') || return 1
    [ -n "$out" ] && printf '%s\n' "$out"
    n=$(printf '%s' "$out" | grep -c . || true)
    [ "$n" -lt 100 ] && return 0
    page=$((page + 1))
  done
}

while :; do
  state=$(pr_field '"\(.state) \(.merged) \(.head.sha)"')
  if [ -n "$state" ]; then
    set -- $state
    [ "$2" = true ] && finish merged
    [ "$1" = closed ] && finish closed
    [ "$3" != "$SHA" ] && finish head-moved "new=$3"
  fi

  if [ "$MODE" = ci ]; then
    # Wait for the CI workflow run to exist (a fresh push has none for a moment), for every
    # workflow run on the head to finish (a re-run reopens its run), then for every check run.
    wf=$(gh api "repos/$REPO/actions/runs?head_sha=$SHA&per_page=100" \
      --jq '"\([.workflow_runs[] | select(.name == "CI")] | length) \([.workflow_runs[] | select(.status != "completed")] | length) \([.workflow_runs[] | select(.name == "CI") | .run_attempt] | max // 0)"' \
      2>/dev/null || echo "0 1 0")
    set -- $wf
    # After a re-run request, a still-completed CI run is the superseded attempt: remember its
    # attempt number on the first poll and wait for a later one.
    if [ "$AFTER_RERUN" = 1 ] && [ -z "$STALE_ATTEMPT" ]; then
      if [ "$2" -eq 0 ]; then STALE_ATTEMPT=$3; else STALE_ATTEMPT=-1; fi
    fi
    if [ "$1" -gt 0 ] && [ "$2" -eq 0 ] && [ "$3" -gt "${STALE_ATTEMPT:--1}" ] \
        && runs=$(check_runs) && [ -n "$runs" ] \
        && ! printf '%s\n' "$runs" | grep -qv '^completed '; then
      failed=$(printf '%s\n' "$runs" \
        | awk '$2 != "success" && $2 != "skipped" && $2 != "neutral" { $1 = ""; $2 = ""; sub(/^  /, ""); print }' \
        | paste -sd, -)
      [ -z "$failed" ] && finish green
      finish red "failed=$failed"
    fi
  else
    reviewed=$(gh api "repos/$REPO/pulls/$PR/reviews?per_page=100" \
      --jq "[.[] | select(.user.login == \"coderabbitai[bot]\" and .commit_id == \"$SHA\")] | length" \
      2>/dev/null || echo 0)
    commented=$(gh api "repos/$REPO/issues/$PR/comments?since=$START_ISO&per_page=100" \
      --jq '[.[] | select(.user.login == "coderabbitai[bot]")] | length' 2>/dev/null || echo 0)
    [ "${reviewed:-0}" -gt 0 ] || [ "${commented:-0}" -gt 0 ] && finish reviewed
  fi

  [ $(( $(date +%s) - START )) -ge $(( MAX * 60 )) ] && finish timeout
  sleep "$POLL"
done
