#!/usr/bin/env bash
# A practice copy on real data reaches nobody and changes nothing by itself: bash deploy/pods/practice.sh IMAGE
NAME=${NAME:-silicon-payments-practice}
. "$(dirname "${BASH_SOURCE[0]}")/stack.sh"
use_image "${1:-}"
trap leave EXIT
clean_up
start_network
start_postgres
migrate
start_standin
start_closed_network
start_copy 1 -e PAYMENTS_TIMER=off
python3 "$PODS/practice.py"
