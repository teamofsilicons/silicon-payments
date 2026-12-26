#!/usr/bin/env bash
# Every route of the API over HTTP, at two copies of a finished image: bash deploy/pods/api-test.sh IMAGE
NAME=${NAME:-silicon-payments-api-test}
. "$(dirname "${BASH_SOURCE[0]}")/stack.sh"
use_image "${1:-}"
trap leave EXIT
clean_up
start_network
start_postgres
migrate
start_standin
start_closed_network
# The test starts every pass of the timed work itself.
start_copy 1 -e PAYMENTS_TIMER=off
start_copy 2 -e PAYMENTS_TIMER=off
python3 "$PODS/api_test.py"
