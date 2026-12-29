"""What the tests in this folder share: calls to the copies, to the stand-in and to the database, and PASS or FAIL."""
import concurrent.futures
import contextlib
import datetime
import hashlib
import hmac
import http.client
import json
import os
import re
import subprocess
import time
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
NAME = os.environ["NAME"]
FAILED, CHECKED = [], []
TOKENS = set()  # every session token of this run: none may ever be in a log


def check(what, ok, numbers=""):
    print(f"{'PASS' if ok else 'FAIL'}  {what}" + (f"  [{numbers}]" if numbers != "" else ""), flush=True)
    CHECKED.append(what)
    if not ok:
        FAILED.append(what)
    return ok


def docker(*args, **kw):
    return subprocess.run(["docker", *args], check=True, capture_output=True, text=True, **kw).stdout.strip()


def stack(command):
    """Runs one of the functions of stack.sh."""
    subprocess.run(["bash", "-c", f'. "{HERE}/stack.sh"; {command}'], check=True)


def sql(query, database="payments"):
    return docker("exec", "-i", f"{NAME}-postgres", "psql", "-h", "127.0.0.1", "-U", "postgres", "-d", database, "-AtqX", "-v", "ON_ERROR_STOP=1", input=query,
                  ).strip()


def dump():
    """Everything that is in the database, to compare. The first lines hold a value that is new each time."""
    everything = docker("exec", f"{NAME}-postgres", "pg_dump", "-h", "127.0.0.1", "-U", "postgres", "-d", "payments", "--data-only")
    return "\n".join(line for line in everything.splitlines() if not re.match(r"\\(un)?restrict ", line))


INSIDE = """
import json, sys, time, urllib.error, urllib.request
for host, method, path, wait, headers, body in json.loads(sys.argv[1]):
    until = time.time() + wait
    while True:
        try:
            r = urllib.request.urlopen(urllib.request.Request(f"http://{host}:8080{path}", method=method, data=body.encode() if body else b"{}" if method == "POST" else None, headers={"content-type": "application/json", **headers}), timeout=20)
            answer = [r.status, r.read().decode()]
        except urllib.error.HTTPError as e:
            answer = [e.code, e.read().decode()]
        except OSError as e:
            answer = [0, repr(e)]
        if answer[0] == 200 or time.time() > until:
            break
        time.sleep(0.3)
    print(json.dumps(answer))
"""


def inside(*calls):
    """Calls a copy that is only in the closed network, from the stand-in's container: (host, method, path, seconds to wait for a 200, headers, body)."""
    calls = [(*c, *(0, {}, "")[len(c) - 3:]) for c in calls]
    return [json.loads(line) for line in docker("exec", f"{NAME}-standin", "python3", "-c", INSIDE, json.dumps(calls)).splitlines()]


def rows(query):
    return json.loads(sql(f"SELECT COALESCE(json_agg(x),'[]') FROM ({query}) x"))


class Answer:
    def __init__(self, status, headers, raw, seconds):
        self.status, self.headers, self.raw, self.seconds = status, headers, raw, seconds
        try:
            self.body = json.loads(raw)
        except ValueError:
            self.body = None

    @property
    def code(self):
        return self.body["error"]["code"] if isinstance(self.body, dict) and "error" in self.body else None

    def __repr__(self):
        return f"{self.status} {self.raw[:300]!r}"


class Server:
    """One copy, or the stand-in, reached through the port Docker gave it."""

    def __init__(self, name, port=8080):
        self.name, self.inside = f"{NAME}-{name}", port
        self.find()

    def find(self):
        self.port = int(docker("port", self.name, str(self.inside)).splitlines()[0].rsplit(":", 1)[1])

    def connect(self, timeout=40):
        return http.client.HTTPConnection("127.0.0.1", self.port, timeout=timeout)

    def call(self, method, path, body=None, token=None, proof=None, key=None, headers=None, raw=None, connection=None, timeout=40):
        own = connection is None
        connection = connection or self.connect(timeout)
        headers = dict(headers or {})
        if token:
            headers["authorization"] = f"Bearer {token}"
        if proof:
            headers["authorization"] = f"Proof proof-{proof}"
        if method != "GET" and key is None:
            key = str(uuid.uuid4())
        if key:
            headers["idempotency-key"] = key
        if raw is None and body is not None:
            raw = json.dumps(body).encode()
        if raw is not None:
            headers.setdefault("content-type", "application/json")
        started = time.monotonic()
        try:
            connection.request(method, path, body=raw, headers=headers)
            response = connection.getresponse()
            return Answer(response.status, response.headers, response.read().decode(errors="replace"), time.monotonic() - started)
        finally:
            if own:
                connection.close()

    def get(self, path, **kw):
        return self.call("GET", path, **kw)

    def post(self, path, body=None, **kw):
        return self.call("POST", path, body if body is not None else {}, **kw)

    def ready(self, seconds=40, path="/readyz"):
        until = time.monotonic() + seconds
        while time.monotonic() < until:
            try:
                if self.get(path, timeout=5).status == 200:
                    return True
            except (OSError, http.client.HTTPException):
                pass
            time.sleep(0.2)
        return False

    def sign_in(self, name):
        """name: 'asha' a Carbon, 'si.nova' a Silicon of c:asha, or as standin.py describes."""
        answer = self.post("/v1/auth/slt", {"slt": f"slt-{name}-{uuid.uuid4().hex}"})
        assert answer.status == 200, answer
        TOKENS.add(answer.body["session_token"])
        return User(name, answer.body["session_token"], answer.body["account"]["uuid"])


class User:
    def __init__(self, name, token, account):
        self.name, self.token, self.uuid = name, token, account


class StandIn(Server):
    def __init__(self):
        super().__init__("standin", 9000)

    def log(self, what=None):
        return [e for e in self.get("/control/log").body["items"] if what in (None, e["what"])]

    def counts(self):
        return self.get("/control/counts").body

    def reset(self):
        self.post("/control/reset")

    def set(self, **settings):
        return self.post("/control/set", settings).body

    def sign_out(self, user):
        """Every sign-in of this account ends at Silicon Accounts. Payments isn't told by the browser."""
        self.post("/control/sign-out", {"name": user.name})

    def pay(self, order, status):
        """Somebody pays at Razorpay's checkout."""
        return self.post("/control/pay", {"order_id": order, "status": status}).body


def signed(secret, text):
    return hmac.new(os.environ[secret].encode(), text.encode(), hashlib.sha256).hexdigest()


def razorpay_says(server, event, payment, event_id, signature=None):
    """Razorpay's own message about a payment, signed as Razorpay signs it."""
    body = json.dumps({"event": event, "payload": {"payment": {"entity": payment}, **({"order": {"entity": {"id": payment["order_id"]}}} if event == "order.paid" else {})}})
    headers = {"x-razorpay-event-id": event_id, "x-razorpay-signature": signed("TEST_WEBHOOK_SECRET", body) if signature is None else signature}
    return server.call("POST", "/v1/razorpay/webhook", raw=body.encode(), headers=headers, key="")


def confirm(server, user, topup, payment):
    """What the browser sends after a payment."""
    return server.post(f"/v1/topups/{topup}/confirm", {"razorpay_payment_id": payment["id"], "razorpay_signature": signed("TEST_KEY_SECRET", f"{payment['order_id']}|{payment['id']}")}, token=user.token)


def at_once(*calls):
    """Runs them at the same moment and gives back what each gave back."""
    with concurrent.futures.ThreadPoolExecutor(max(1, len(calls))) as pool:
        return [f.result() for f in [pool.submit(c) for c in calls]]


TROUBLE = []  # (from, until): when this test itself took the database away


@contextlib.contextmanager
def without_database():
    """Postgres hangs until this ends. Errors about the database are the test's own doing for exactly that long."""
    started = datetime.datetime.now(datetime.timezone.utc)
    docker("pause", f"{NAME}-postgres")
    try:
        yield
    finally:
        docker("unpause", f"{NAME}-postgres")
        TROUBLE.append((started.isoformat()[:23], datetime.datetime.now(datetime.timezone.utc).isoformat()[:23]))


def check_logs(copies, allowed=()):
    """The logs are JSON lines without a secret, a token or an email address, and without an error the test did not cause."""
    lines = [line for copy in copies for line in subprocess.run(["docker", "logs", copy], capture_output=True, text=True, check=True).stderr.splitlines()
             + subprocess.run(["docker", "logs", copy], capture_output=True, text=True, check=True).stdout.splitlines()]
    check_log_lines(lines, allowed)


def check_log_lines(lines, allowed=()):
    bad, errors, private = [], [], []
    secrets = [os.environ[k] for k in ("PG_PASSWORD", "TEST_APP_SECRET", "TEST_ENCRYPTION_KEY", "MADE_UP_KEY", "TEST_KEY_SECRET", "TEST_WEBHOOK_SECRET", "TEST_EMAIL_TOKEN")]
    for line in lines:
        try:
            entry = json.loads(line)
        except ValueError:
            bad.append(line)
            continue
        ours = entry.get("message") == "Database operation failed" and any(a <= entry["timestamp"][:23] <= b for a, b in TROUBLE)
        if entry.get("level") == "ERROR" and not ours and not any(a in line for a in allowed):
            errors.append(line)
        if any(s in line for s in secrets) or any(t in line for t in TOKENS) or any(p in line for p in ("eyJ", "refresh-", "slt-", "proof-", "@example.test", "whsec_")):
            private.append(line)
    check("Every line of the logs is JSON", not bad, f"{len(lines)} lines, {len(bad)} are not {bad[:2] if bad else ''}")
    check("No error in the logs that the test did not cause", not errors, f"{len(errors)} {errors[:3] if errors else ''}")
    check("No secret, token or email address in the logs", not private, f"{len(private)} {private[:2] if private else ''}")


def finish():
    print(f"\n{f'ALL {len(CHECKED)} PASSED' if CHECKED and not FAILED else 'FAILED: ' + ('; '.join(FAILED) or 'nothing was checked')}", flush=True)
    raise SystemExit(1 if FAILED or not CHECKED else 0)
