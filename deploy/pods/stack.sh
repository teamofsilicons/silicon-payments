# Functions that build the image and start Postgres, the stand-in and copies of the server in Docker.
# Source it after setting NAME, the start of every name it makes. Only throwaway values, made here for each run.
#
#   NAME=silicon-payments-mytest; . deploy/pods/stack.sh
#   trap clean_up EXIT; clean_up; build_image; start_network; start_postgres; migrate; start_standin; start_copy 1
set -euo pipefail
PODS=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
export NAME IMAGE=${IMAGE:-silicon-payments-pod}
# Already on every machine that built the image, and it has Python.
PYTHON_IMAGE=rust:1-bookworm

random() { od -An -N"$1" -tx1 /dev/urandom | tr -d ' \n'; }
export PG_PASSWORD=${PG_PASSWORD:-$(random 16)}
export TEST_APP_SECRET=${TEST_APP_SECRET:-standin_$(random 16)}
export TEST_ENCRYPTION_KEY=${TEST_ENCRYPTION_KEY:-$(head -c 32 /dev/urandom | base64 | tr -d '\n')}
export TEST_KEY_SECRET=${TEST_KEY_SECRET:-standin_$(random 16)}
export TEST_WEBHOOK_SECRET=${TEST_WEBHOOK_SECRET:-standin_$(random 16)}
export TEST_EMAIL_TOKEN=${TEST_EMAIL_TOKEN:-standin_$(random 16)}
DATABASE_URL="postgres://postgres:$PG_PASSWORD@postgres/payments"

clean_up() {
  docker ps -aq --filter "name=^/$NAME-" | xargs docker rm -fv >/dev/null 2>&1 || true
  docker network rm "$NAME" >/dev/null 2>&1 || true
}
build_image() { docker build -t "$IMAGE" "$PODS/../.."; }
start_network() { docker network create "$NAME" >/dev/null; }

# In memory, so nothing is left behind.
start_postgres() {
  docker run -d --name "$NAME-postgres" --network "$NAME" --network-alias postgres --tmpfs /var/lib/postgresql/data \
    -e POSTGRES_PASSWORD="$PG_PASSWORD" -e POSTGRES_DB=payments postgres:17-alpine >/dev/null
  local tries=0
  until docker exec "$NAME-postgres" pg_isready -q -h 127.0.0.1 -U postgres -d payments; do
    tries=$((tries + 1)); [ $tries -lt 60 ] || { docker logs "$NAME-postgres"; return 1; }
    sleep 0.5
  done
}
# Accounts, Organizations, Apps, Ting, Razorpay, exchange rates, Postmark and a seller's server in one. DELAY_MS slows every answer.
start_standin() {
  docker create --name "$NAME-standin" --network "$NAME" --network-alias standin -p 127.0.0.1::9000 \
    "$PYTHON_IMAGE" python3 /standin.py --port 9000 --delay-ms "${DELAY_MS:-0}" >/dev/null
  docker cp -q "$PODS/standin.py" "$NAME-standin:/standin.py"
  docker start "$NAME-standin" >/dev/null
}
migrate() { docker run --rm --network "$NAME" --read-only -e PAYMENTS_DATABASE_URL="$DATABASE_URL" "$IMAGE" migrate; }

# start_copy NUMBER [more settings for docker run]
start_copy() {
  local number=$1; shift
  docker run -d --name "$NAME-copy-$number" --network "$NAME" -p 127.0.0.1::8080 \
    --read-only --tmpfs /tmp --cap-drop ALL --security-opt no-new-privileges --memory 256m \
    -e PAYMENTS_ENVIRONMENT=development -e PAYMENTS_DELIVERY=live \
    -e PAYMENTS_DATABASE_URL="$DATABASE_URL" -e PAYMENTS_ENCRYPTION_KEY="$TEST_ENCRYPTION_KEY" -e PAYMENTS_APP_SECRET="$TEST_APP_SECRET" \
    -e PAYMENTS_ADMINS=c:admin \
    -e SILICON_PAYMENTS_URL=https://payments.example.test -e SILICON_PAYMENTS_BACKEND_URL=https://backend.payments.example.test \
    -e SILICON_ACCOUNTS_BACKEND_URL=http://standin:9000 -e SILICON_ORGANIZATIONS_BACKEND_URL=http://standin:9000 \
    -e SILICON_APPS_BACKEND_URL=http://standin:9000 -e SILICON_TING_BACKEND_URL=http://standin:9000 \
    -e PAYMENTS_POSTMARK_URL=http://standin:9000/email -e PAYMENTS_POSTMARK_TOKEN="$TEST_EMAIL_TOKEN" \
    -e PAYMENTS_FX_URL=http://standin:9000/fx -e PAYMENTS_RAZORPAY_URL=http://standin:9000/rzp \
    -e RAZORPAY_KEY_ID=standin_key -e RAZORPAY_KEY_SECRET="$TEST_KEY_SECRET" -e RAZORPAY_WEBHOOK_SECRET="$TEST_WEBHOOK_SECRET" \
    "$@" "$IMAGE" serve >/dev/null
}
