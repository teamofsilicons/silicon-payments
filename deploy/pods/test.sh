#!/usr/bin/env bash
# All tests of the finished backend: bash deploy/pods/test.sh IMAGE
# It never builds an image. It ends with 0 only if every test ran and passed. LOGS=folder keeps the logs of the copies.
set -uo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
[ -n "${1:-}" ] && docker image inspect "$1" >/dev/null 2>&1 || { echo "Say which finished image to test: bash deploy/pods/test.sh IMAGE"; exit 2; }
out=$(mktemp -d); trap 'rm -rf "$out"' EXIT
tests=(two-copies api-test practice crash old-data daily-check)
pids=()
# Side by side: each has its own network, database and stand-in.
for test in "${tests[@]}"; do bash "$here/$test.sh" "$1" >"$out/$test" 2>&1 & pids+=($!); done
failed=0
for i in "${!tests[@]}"; do
  wait "${pids[$i]}"; code=$?
  echo; echo "=== ${tests[$i]}.sh"; cat "$out/${tests[$i]}"
  [ $code = 0 ] && grep -qE "^ALL [1-9][0-9]* PASSED$" "$out/${tests[$i]}" || { failed=1; echo "=== ${tests[$i]}.sh FAILED (exit $code)"; }
done
echo; echo "$(cat "$out"/* | grep -c '^PASS') checks passed, $(cat "$out"/* | grep -c '^FAIL') failed."
exit $failed
