#!/usr/bin/env bash
# Proves that two copies of the server work side by side: bash deploy/pods/two-copies.sh IMAGE   (needs Docker and Python 3.9)
# Every check prints PASS or FAIL. LOGS=folder keeps the logs of the copies.
NAME=${NAME:-silicon-payments-two-copies}
. "$(dirname "${BASH_SOURCE[0]}")/stack.sh"
use_image "${1:-}"
trap leave EXIT
clean_up
start_network
start_postgres
python3 "$PODS/two_copies.py"
