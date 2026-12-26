# Functions that build the image and start Postgres, the stand-in and copies of the server in Docker.
# Source it after setting NAME, the start of every name it makes. Only throwaway values, made here for each run.
#
#   NAME=silicon-payments-mytest; . deploy/pods/stack.sh; use_image silicon-payments-pod
#   trap leave EXIT; clean_up; start_network; start_postgres; migrate; start_standin; start_copy 1
set -euo pipefail
PODS=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
export NAME IMAGE=${IMAGE:-silicon-payments-pod}
# Already on every machine that built the image, and it has Python.
PYTHON_IMAGE=${PYTHON_IMAGE:-rust:1-trixie}

random() { od -An -N"$1" -tx1 /dev/urandom | tr -d ' \n'; }
export PG_PASSWORD=${PG_PASSWORD:-$(random 16)}
export TEST_APP_SECRET=${TEST_APP_SECRET:-standin_$(random 16)}
export TEST_ENCRYPTION_KEY=${TEST_ENCRYPTION_KEY:-$(head -c 32 /dev/urandom | base64 | tr -d '\n')}
export MADE_UP_KEY=${MADE_UP_KEY:-$(head -c 32 /dev/urandom | base64 | tr -d '\n')}
export TEST_KEY_SECRET=${TEST_KEY_SECRET:-standin_$(random 16)}
export TEST_WEBHOOK_SECRET=${TEST_WEBHOOK_SECRET:-standin_$(random 16)}
export TEST_EMAIL_TOKEN=${TEST_EMAIL_TOKEN:-standin_$(random 16)}
# As in production: only over TLS, and only to a server whose certificate is right.
address() { echo "postgres://postgres:$PG_PASSWORD@$1/${DATABASE:-payments}?sslmode=verify-full&sslrootcert=/certificates/$2"; }
DATABASE_URL=$(address postgres rds.pem)

clean_up() {
  docker ps -aq --filter "name=^/$NAME-" | xargs docker rm -fv >/dev/null 2>&1 || true
  docker network rm "$NAME" "$NAME-closed" >/dev/null 2>&1 || true
  docker volume rm "$NAME-certificates" >/dev/null 2>&1 || true
}
# For every script here: the image is its first argument. Nothing but build_image ever builds one.
use_image() {
  IMAGE=${1:-}
  [ -n "$IMAGE" ] && docker image inspect "$IMAGE" >/dev/null 2>&1 || { echo "Say which finished image to test: bash $0 IMAGE   (docker build -t silicon-payments-pod . makes one)"; exit 2; }
}
# At the end of a script, however it ends. LOGS=folder keeps the logs.
leave() {
  local code=$?
  if [ -n "${LOGS:-}" ]; then
    mkdir -p "$LOGS"
    for name in $(docker ps -a --filter "name=^/$NAME-" --format '{{.Names}}'); do docker logs "$name" >"$LOGS/$name.log" 2>&1 || true; done
  fi
  clean_up
  exit $code
}
build_image() { docker build -t "$IMAGE" "$PODS/../.."; }
start_network() { docker network create "$NAME" >/dev/null; }
# A second network without a way out. Whoever is only in it reaches Postgres and the stand-in, and nothing real: the
# live names lead to the stand-in, which writes down every try.
start_closed_network() {
  docker network create --internal "$NAME-closed" >/dev/null
  docker network connect --alias postgres "$NAME-closed" "$NAME-postgres"
  local aliases=(--alias standin) host
  for host in backend.accounts backend.organizations backend.apps backend.ting backend.payments payments accounts developers; do aliases+=(--alias "$host.teamofsilicons.com"); done
  for host in api.razorpay.com api.postmarkapp.com open.er-api.com; do aliases+=(--alias "$host"); done
  docker network connect "${aliases[@]}" "$NAME-closed" "$NAME-standin"
}

# rds.pem signs the certificate of Postgres, wrong.pem signs nothing. Like everything here they live as long as the test.
make_certificates() {
  local said
  said=$(docker run --rm -v "$NAME-certificates:/certificates" "$PYTHON_IMAGE" sh -euc '
    cd /certificates
    key="-newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes"
    for ca in rds wrong; do openssl req -x509 $key -days 2 -subj "/CN=$ca" -keyout "/tmp/$ca.key" -out "$ca.pem"; done
    openssl req $key -subj /CN=postgres -keyout server.key -out /tmp/server.csr
    echo "subjectAltName=DNS:postgres" > /tmp/names
    openssl x509 -req -in /tmp/server.csr -CA rds.pem -CAkey /tmp/rds.key -CAserial /tmp/serial -CAcreateserial -days 2 -extfile /tmp/names -out server.crt
    chown 70:70 server.key; chmod 600 server.key; chmod 644 rds.pem wrong.pem server.crt' 2>&1) || { echo "$said"; return 1; }
}
# In memory, so nothing is left behind.
start_postgres() {
  make_certificates
  docker run -d --name "$NAME-postgres" --network "$NAME" --network-alias postgres --network-alias other-name --tmpfs /var/lib/postgresql \
    -v "$NAME-certificates:/certificates:ro" -e POSTGRES_PASSWORD="$PG_PASSWORD" -e POSTGRES_DB=payments postgres:18-alpine \
    -c ssl=on -c ssl_cert_file=/certificates/server.crt -c ssl_key_file=/certificates/server.key >/dev/null
  local tries=0
  until docker exec "$NAME-postgres" pg_isready -q -h 127.0.0.1 -U postgres -d payments; do
    tries=$((tries + 1)); [ $tries -lt 60 ] || { docker logs "$NAME-postgres"; return 1; }
    sleep 0.5
  done
}
# Accounts, Organizations, Apps, Ting, Razorpay, exchange rates, Postmark and a seller's server in one. DELAY_MS slows every answer.
start_standin() {
  docker create --name "$NAME-standin" --network "$NAME" --network-alias standin -p 127.0.0.1::9000 \
    "$PYTHON_IMAGE" python3 /standin.py --port 9000 --https-port 443 --delay-ms "${DELAY_MS:-0}" >/dev/null
  docker cp -q "$PODS/standin.py" "$NAME-standin:/standin.py"
  docker start "$NAME-standin" >/dev/null
}
# migrate [another address of the database]
migrate() { docker run --rm --network "$NAME" --read-only -v "$NAME-certificates:/certificates:ro" -e PAYMENTS_DATABASE_URL="${1:-$DATABASE_URL}" "$IMAGE" migrate; }

# start_copy NUMBER [more settings for docker run]
start_copy() {
  local number=$1; shift
  docker run -d --name "$NAME-copy-$number" --network "$NAME" -p 127.0.0.1::8080 \
    --read-only --tmpfs /tmp --cap-drop ALL --security-opt no-new-privileges --memory 256m -v "$NAME-certificates:/certificates:ro" \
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

# How the infrastructure starts one on a copy of the real data (README.md), but in the closed network.
# start_practice NAME [more settings for docker run]
start_practice() {
  local name=$1; shift
  docker run -d --name "$NAME-$name" --network "$NAME-closed" --network-alias "$name" \
    --read-only --cap-drop ALL --security-opt no-new-privileges --memory 256m -v "$NAME-certificates:/certificates:ro" \
    -e PAYMENTS_ENVIRONMENT=staging -e PAYMENTS_TIMER=off \
    -e PAYMENTS_DATABASE_URL="$DATABASE_URL" -e PAYMENTS_ENCRYPTION_KEY="$MADE_UP_KEY" -e PAYMENTS_APP_SECRET=practice \
    -e RAZORPAY_KEY_ID=practice -e RAZORPAY_KEY_SECRET=practice -e RAZORPAY_WEBHOOK_SECRET=practice -e PAYMENTS_POSTMARK_TOKEN=practice \
    "$@" "$IMAGE" serve >/dev/null
}
