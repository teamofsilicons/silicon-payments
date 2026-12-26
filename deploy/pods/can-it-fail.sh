#!/usr/bin/env bash
# Proves that two-copies.sh notices it when work is done twice: bash deploy/pods/can-it-fail.sh IMAGE
# The same test with the same image, on a database that quietly undoes what a copy claims. It has to fail, at these checks.
out=$(mktemp); trap 'rm -f "$out"' EXIT
NAME=silicon-payments-can-it-fail UNDO_CLAIMS=1 bash "$(dirname "${BASH_SOURCE[0]}")/two-copies.sh" "$@" >"$out" 2>&1
code=$?
grep -E "^FAIL" "$out"
[ $code = 1 ] && grep -q "^FAIL .*one order and one charge for each" "$out" && grep -q "^FAIL .*150 webhooks and 150 notifications waiting" "$out" && { echo "It can fail."; exit 0; }
tail -30 "$out"; echo "The test did not notice it (exit $code)."; exit 1
