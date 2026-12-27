#!/usr/bin/env bash
# The nightly check with Razorpay always sees the whole day before, whatever Check Now did: bash deploy/pods/daily-check.sh IMAGE
NAME=${NAME:-silicon-payments-daily-check}
. "$(dirname "${BASH_SOURCE[0]}")/stack.sh"
use_image "${1:-}"
trap leave EXIT
clean_up
start_network
start_postgres
migrate
start_standin
# The test itself says when a pass of the timed work comes, because it moves the clock from day to day.
start_copy 1 -e PAYMENTS_TIMER=off
start_copy 2 -e PAYMENTS_TIMER=off
python3 "$PODS/daily_check.py"
