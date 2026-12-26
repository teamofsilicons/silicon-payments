#!/usr/bin/env bash
# Proves that two copies of the server work side by side: bash deploy/pods/two-copies.sh   (needs Docker and Python 3.9)
# Every check prints PASS or FAIL. LOGS=folder keeps the logs of the copies. KEEP_IMAGE=1 leaves the image as it is.
NAME=silicon-payments-two-copies
. "$(dirname "${BASH_SOURCE[0]}")/stack.sh"

leave() {
  local code=$?
  if [ -n "${LOGS:-}" ]; then
    mkdir -p "$LOGS"
    for name in $(docker ps -a --filter "name=^/$NAME-" --format '{{.Names}}'); do docker logs "$name" >"$LOGS/$name.log" 2>&1 || true; done
  fi
  clean_up
  exit $code
}
trap leave EXIT
clean_up
[ -n "${KEEP_IMAGE:-}" ] || build_image
start_network
start_postgres
python3 "$PODS/two_copies.py"
