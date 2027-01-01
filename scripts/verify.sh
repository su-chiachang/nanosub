#!/usr/bin/env bash
# The one acceptance command: build, unit tests, then the in-app self-tests in a real window.
# Usage: scripts/verify.sh [--unit | --gui] [--no-build] [self-test name ...]
#   --unit      build and unit tests only (no window needed)
#   --gui       self-tests only, on the release binary
#   --no-build  use the binary that is already there
#   names       column groups minimap themes vi plugins (default: all)
#
# The self-tests need an unlocked screen and an English input source (see the README's Vi mode
# section). A self-test passes only if it exits 0, prints its "0 failure(s)" line, and prints no
# FAIL, NOT PAINTED or skipped step: some self-tests exit 0 even when a check failed.
# Everything is written to <target>/verify/. Works with macOS's bash 3.2.
set -uo pipefail
cd "$(dirname "$0")/.." || exit 2

unit=1 gui=1 build=1 names=""
for argument in "$@"; do
  case "$argument" in
    --unit) gui=0 ;;
    --gui) unit=0 ;;
    --no-build) build=0 ;;
    column|groups|minimap|themes|vi|plugins) names="$names $argument" ;;
    *) echo "unknown argument: $argument" >&2; sed -n '3,7p' "$0" >&2; exit 2 ;;
  esac
done
[ "$unit" = 0 ] && [ "$gui" = 0 ] && { echo "--unit and --gui exclude each other" >&2; exit 2; }
[ -n "$names" ] || names="column groups minimap themes vi plugins"

target="${CARGO_TARGET_DIR:-target}"
binary="${NANOSUB_VERIFY_BINARY:-$target/release/nanosub}"
limit="${NANOSUB_VERIFY_TIMEOUT:-120}"
logs="$target/verify"
mkdir -p "$logs" || exit 2
scratch=$(mktemp -d "${TMPDIR:-/tmp}/nanosub-verify.XXXXXX") || exit 2
child=""
cleanup() {
  [ -n "$child" ] && kill "$child" 2>/dev/null
  rm -rf "$scratch"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

summary="$logs/summary.txt"
failed=0
{
  echo "commit $(git rev-parse --short HEAD 2>/dev/null || echo unknown)$([ -n "$(git status --porcelain 2>/dev/null)" ] && echo ' + uncommitted changes')"
  echo "date   $(date '+%Y-%m-%d %H:%M:%S')"
  echo "system $(uname -sm)"
} >"$summary"
cat "$summary"

record() { # status, name, detail
  printf '%-5s %-10s %s\n' "$1" "$2" "$3" | tee -a "$summary"
  [ "$1" = FAIL ] && failed=$((failed + 1))
  return 0
}

step() { # name, command...
  local name="$1"; shift
  echo "... $name: $*"
  if "$@" >"$logs/$name.log" 2>&1; then
    record PASS "$name" "$(grep -E '^test result:' "$logs/$name.log" | head -n 1)"
  else
    record FAIL "$name" "see $logs/$name.log"
    tail -n 20 "$logs/$name.log"
    return 1
  fi
}

# Runs one self-test with scratch settings, so the real session is never touched.
run_selftest() { # name, log
  local name="$1" log="$2" dir files="" n variable status waited=0
  dir=$(mktemp -d "$scratch/$name.XXXXXX") || return 2
  variable="NANOSUB_SELFTEST_$(echo "$name" | tr '[:lower:]' '[:upper:]')"
  awk 'BEGIN { for (i = 1; i <= 1000; i++) print "line " i " of the scratch file" }' >"$dir/lines.txt"
  awk 'BEGIN { for (i = 1; i <= 80000; i++) print "a large file line" }' >"$dir/big.txt" # 1.44 MB
  case "$name" in
    column) files="$dir/column.rs" ;;
    groups)
      for n in a b c d e; do
        echo "file $n" >"$dir/$n.txt"
        files="$files${files:+:}$dir/$n.txt"
      done ;;
    minimap|vi) files="$dir/lines.txt:$dir/big.txt" ;;
  esac
  env "$variable=1" NANOSUB_SELFTEST_FILES="$files" \
    NANOSUB_SESSION_FILE="$dir/session.json" NANOSUB_SETTINGS_FILE="$dir/settings.json" \
    NANOSUB_KEYMAP_FILE="$dir/keymap.json" NANOSUB_SNIPPETS_FILE="$dir/snippets.json" \
    NANOSUB_SOCKET="$dir/socket" "$binary" >"$log" 2>&1 &
  child=$!
  while kill -0 "$child" 2>/dev/null; do
    if [ "$waited" -ge "$limit" ]; then
      kill "$child" 2>/dev/null; sleep 1; kill -9 "$child" 2>/dev/null
      wait "$child" 2>/dev/null; child=""
      echo "verify: stopped after $limit s" >>"$log"
      reason="no result within $limit s"
      return 1
    fi
    sleep 1; waited=$((waited + 1))
  done
  wait "$child"; status=$?; child=""
  if grep -q "^selftest $name.* FAIL " "$log"; then
    reason="$(grep -c "^selftest $name.* FAIL " "$log") check(s) failed"
  elif grep -q 'NOT PAINTED' "$log"; then
    reason="window not painted (is the screen unlocked?)"
  elif grep -q '^selftest .*skipped' "$log"; then
    reason="a step was skipped"
  elif [ "$status" != 0 ]; then
    reason="exit status $status"
  elif ! grep -qE "^selftest $name: 0 failure\(s\)" "$log"; then
    reason="no \"0 failure(s)\" line"
  else
    reason="$(grep -c "^selftest $name ok " "$log") checks"
    return 0
  fi
  return 1
}

if [ "$build" = 1 ]; then
  step build cargo build --release --locked || { echo "FAILED"; exit 1; }
fi
if [ "$unit" = 1 ]; then
  step unit cargo test --release --locked
fi
if [ "$gui" = 1 ]; then
  if [ ! -x "$binary" ]; then
    record FAIL gui "no binary at $binary"
  else
    for name in $names; do
      if run_selftest "$name" "$logs/$name.log"; then
        record PASS "$name" "$reason"
      elif [ "$name" = vi ]; then
        # The README records vi failures that depend on timing and the input source.
        first="$reason"
        if run_selftest vi "$logs/vi-retry.log"; then
          record FLAKY vi "first run: $first; second run passed"
        else
          record FAIL vi "twice: $first; $reason (English input source?)"
        fi
      else
        record FAIL "$name" "$reason, see $logs/$name.log"
        grep -E 'FAIL|NOT PAINTED|skipped' "$logs/$name.log" | head -n 5
      fi
    done
  fi
fi

if [ "$failed" = 0 ]; then
  echo "PASSED" | tee -a "$summary"
else
  echo "FAILED: $failed step(s)" | tee -a "$summary"
  exit 1
fi
