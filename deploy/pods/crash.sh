#!/usr/bin/env bash
# One copy is killed in the middle of handling money, and started again with nothing kept: bash deploy/pods/crash.sh IMAGE
NAME=${NAME:-silicon-payments-crash}
. "$(dirname "${BASH_SOURCE[0]}")/stack.sh"
use_image "${1:-}"
trap leave EXIT
clean_up
start_network
start_postgres
migrate
start_standin
start_copy 1
python3 "$PODS/crash.py"
