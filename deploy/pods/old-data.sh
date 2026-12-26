#!/usr/bin/env bash
# A database as it was before the pods, with rows in every table, is migrated and used: bash deploy/pods/old-data.sh IMAGE
NAME=${NAME:-silicon-payments-old-data}
. "$(dirname "${BASH_SOURCE[0]}")/stack.sh"
use_image "${1:-}"
trap leave EXIT
clean_up
start_network
start_postgres
echo "--- An empty database"
for changes in 6 0; do migrate | grep "\"changes\":$changes" >/dev/null; echo "PASS  migrate makes $changes changes"; done
start_standin
start_closed_network
start_copy 1 -e PAYMENTS_TIMER=off
python3 "$PODS/old_data.py"
