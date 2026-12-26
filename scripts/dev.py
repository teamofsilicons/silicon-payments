#!/usr/bin/env python3
"""Isolated local Silicon Payments stack. No production account credentials are read.

  python3 scripts/dev.py accounts   # own Postgres + local Silicon Accounts (mocks) + the silicon-payments app fixture
  python3 scripts/dev.py api        # payments-api on :8860; the site is `pnpm -C web dev`, on :8861
  python3 scripts/dev.py stop-api
  python3 scripts/dev.py status
"""
import argparse
import base64
import json
import os
from pathlib import Path
import secrets
import signal
import subprocess
import sys
import time
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
ACCOUNTS = Path(os.environ.get("SILICON_ACCOUNTS_DIR", ROOT.parent / "silicon-accounts"))
DEV = ROOT / ".dev"
PG = Path(os.environ.get("PG_BIN", "/opt/homebrew/opt/postgresql@16/bin"))
PG_PORT, ACCOUNTS_API, ACCOUNTS_SITE, MESSAGING, DIRECTORY, API, SITE = 5560, 8849, 8850, 8852, 8857, 8860, 8861
DB = f"postgres://postgres@127.0.0.1:{PG_PORT}/payments"


def run(args, cwd=ROOT, env=None):
    return subprocess.run([str(arg) for arg in args], cwd=cwd, env=env, check=True)


def private_json(path, value):
    temporary = path.with_suffix(path.suffix + ".tmp")
    with open(temporary, "w", opener=lambda name, flags: os.open(name, flags, 0o600)) as out:
        json.dump(value, out, indent=2)
        out.write("\n")
    temporary.replace(path)


def config():
    DEV.mkdir(mode=0o700, exist_ok=True)
    path = DEV / "runtime.json"
    if not path.exists():
        private_json(path, {
            "app_secret": "sa_app_" + secrets.token_urlsafe(32),
            "demo_app_secret": "sa_app_" + secrets.token_urlsafe(32),
            "encryption_key": base64.b64encode(secrets.token_bytes(32)).decode(),
            "razorpay_webhook_secret": secrets.token_urlsafe(24),
        })
    return json.loads(path.read_text())


def accounts_env():
    return {**os.environ, "ACCOUNTS_PGDATA": str(DEV / "pg"),
            "ACCOUNTS_PGPORT": str(PG_PORT), "ACCOUNTS_DB_NAME": "payments_accounts",
            "ACCOUNTS_DATABASE_URL": f"postgres://postgres@127.0.0.1:{PG_PORT}/payments_accounts",
            "ACCOUNTS_PORT": str(ACCOUNTS_SITE), "ACCOUNTS_API_PORT": str(ACCOUNTS_API),
            "MOCK_OIDC_PORT": "8851", "MOCK_MESSAGING_PORT": str(MESSAGING),
            "FAKE_APPS_PORT": "8853", "MOCK_IRIS_PORT": "8854",
            "DEVELOPER_PORT": "8855", "APPS_API_PORT": "8856",
            "ACCOUNTS_PUBLIC_URL": f"http://localhost:{ACCOUNTS_SITE}",
            # As in production: Accounts gives Silicon Payments names, photos and a Carbon's list of Silicons.
            "ACCOUNTS_PROFILE_DIRECTORY_APP_IDS": "silicon-payments",
            "NEXT_TELEMETRY_DISABLED": "1"}


def prepare():
    cfg = config()
    run([ACCOUNTS / "scripts/dev-db.sh"], cwd=ACCOUNTS, env=accounts_env())
    psql = [str(PG / "psql"), "-h", "127.0.0.1", "-p", str(PG_PORT), "-U", "postgres", "-d", "postgres", "-Atc"]
    if subprocess.check_output(psql + ["select 1 from pg_database where datname='payments'"], text=True).strip() != "1":
        run([PG / "createdb", "-h", "127.0.0.1", "-p", str(PG_PORT), "-U", "postgres", "payments"])
    apps = []
    # silicon-payments itself, plus two pretend sellers used by the acceptance scripts.
    for app_id, name, secret in [("silicon-payments", "Silicon Payments", cfg["app_secret"]),
                                 ("demo-write", "Demo Write", cfg["demo_app_secret"]),
                                 ("demo-studio", "Demo Studio", cfg["demo_app_secret"])]:
        apps.append({"app_id": app_id, "name": name, "description": "Local Silicon Payments fixture",
            "homepage_url": f"http://localhost:{SITE}", "owner_id": "c:payments-fixture",
            "owner_email": "payments-fixture@example.test", "secret": secret, "status": "active",
            "signin_defaults": {"methods": {"email": True, "phone": True, "google": True, "apple": True},
                "required_fields": [], "optional_fields": ["email"], "allow_signup": True,
                "redirect_uris": [f"http://localhost:{SITE}/auth/callback"],
                "allowed_origins": [f"http://localhost:{SITE}"]}})
    private_json(DEV / "apps.json", {"version": 1, "apps": apps})


def seed():
    env = {**accounts_env(), "ACCOUNTS_ENVIRONMENT": "development", "ACCOUNTS_IRIS_BASE_URL": "http://127.0.0.1:8854"}
    run([ACCOUNTS / "target/debug/accounts-seed", "--fake-apps", DEV / "apps.json"], cwd=ACCOUNTS, env=env)


def endpoint(url):
    try:
        with urllib.request.urlopen(url, timeout=2) as response:
            return response.status < 400
    except (OSError, urllib.error.URLError):
        return False


def api_env():
    cfg = config()
    env = {**os.environ, "PAYMENTS_BIND": f"127.0.0.1:{API}", "PAYMENTS_DATABASE_URL": DB,
        "SILICON_ACCOUNTS_BACKEND_URL": f"http://localhost:{ACCOUNTS_API}", "PAYMENTS_APP_SECRET": cfg["app_secret"],
        "SILICON_PAYMENTS_BACKEND_URL": f"http://localhost:{API}", "SILICON_PAYMENTS_URL": f"http://localhost:{SITE}",
        "PAYMENTS_ENCRYPTION_KEY": cfg["encryption_key"],
        "PAYMENTS_ENVIRONMENT": "development", "PAYMENTS_DELIVERY": "local",
        "PAYMENTS_ADMINS": os.environ.get("PAYMENTS_ADMINS", "c:tosadmin"),
        "RAZORPAY_WEBHOOK_SECRET": cfg["razorpay_webhook_secret"],
        "SILICON_ORGANIZATIONS_BACKEND_URL": f"http://localhost:{DIRECTORY}", "SILICON_APPS_BACKEND_URL": f"http://localhost:{DIRECTORY}",
        # Nothing stands in front of it here, so it does not wait for a load balancer when it stops.
        "PAYMENTS_DRAIN_SECONDS": "0",
        "PAYMENTS_LOG": os.environ.get("PAYMENTS_LOG", "info"), "RUST_LOG": os.environ.get("RUST_LOG", "info")}
    for line in (ROOT / ".env").read_text().splitlines() if (ROOT / ".env").exists() else []:
        if "=" in line and not line.startswith("#"):
            key, value = line.split("=", 1)
            env.setdefault(key.strip(), value.strip())
    return env


def stop_api():
    pid_file = DEV / "api.pid"
    if pid_file.exists():
        try:
            pid = int(pid_file.read_text())
            os.kill(pid, signal.SIGTERM)
            # It finishes what runs, 25 seconds at most, and the port is free only then.
            for _ in range(300):
                if subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True).stdout.strip().rstrip("+s") in ("", "Z"):
                    break
                time.sleep(0.1)
        except (ProcessLookupError, ValueError):
            pass
        pid_file.unlink()


def start_directory():
    """The stand-in for Silicon Organizations and Silicon Apps (scripts/mock_directory.py)."""
    if endpoint(f"http://localhost:{DIRECTORY}/v1/apps/x/authors"):
        return
    subprocess.Popen([sys.executable, str(ROOT / "scripts/mock_directory.py"), str(DIRECTORY)], cwd=ROOT,
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)


def start_api():
    stop_api()
    start_directory()
    log_path = DEV / "api.log"
    with open(log_path, "ab", opener=lambda name, flags: os.open(name, flags, 0o600)) as log:
        # The server never changes the database itself.
        subprocess.run([str(ROOT / "target/debug/payments-api"), "migrate"], cwd=ROOT, env=api_env(), stdout=log, stderr=log, check=True)
        proc = subprocess.Popen([str(ROOT / "target/debug/payments-api"), "serve"], cwd=ROOT, env=api_env(),
            stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
    (DEV / "api.pid").write_text(str(proc.pid))
    for _ in range(100):
        if endpoint(f"http://localhost:{API}/readyz"):
            print(f"payments-api: ready at http://localhost:{API}")
            return
        if proc.poll() is not None:
            raise RuntimeError(f"payments-api exited with {proc.returncode}; inspect {log_path}.")
        time.sleep(0.3)
    raise RuntimeError(f"payments-api is not ready; inspect {log_path}.")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("action", choices=["prepare", "accounts", "seed", "api", "stop-api", "reset", "status", "env"])
    parser.add_argument("--build", action="store_true", help="Let Accounts rebuild its binaries (default: use existing)")
    args = parser.parse_args()
    if args.action == "prepare":
        prepare()
    elif args.action == "accounts":
        prepare()
        command = [ACCOUNTS / "scripts/dev.sh", "--detach", "--developer=off"]
        if not args.build:
            command.append("--no-build")
        run(command, cwd=ACCOUNTS, env=accounts_env())
        seed()
    elif args.action == "seed":
        seed()
    elif args.action == "api":
        start_api()
    elif args.action == "stop-api":
        stop_api()
    elif args.action == "reset":  # an empty Silicon Payments database; Accounts keeps its accounts
        stop_api()
        run([PG / "dropdb", "-h", "127.0.0.1", "-p", str(PG_PORT), "-U", "postgres", "--if-exists", "payments"])
        run([PG / "createdb", "-h", "127.0.0.1", "-p", str(PG_PORT), "-U", "postgres", "payments"])
        start_api()
    elif args.action == "env":  # for running tests/scripts against the local stack
        print(json.dumps({k: v for k, v in api_env().items() if k.startswith(("PAYMENTS_", "RAZORPAY_", "SILICON_"))}))
    else:
        for name, url in [("Accounts API", f"http://localhost:{ACCOUNTS_API}/readyz"),
                          ("Accounts site", f"http://localhost:{ACCOUNTS_SITE}/v1/meta"),
                          ("Payments", f"http://localhost:{API}/readyz"),
                          ("Payments site", f"http://localhost:{SITE}/")]:
            print(f"{name}: {'ready' if endpoint(url) else 'not ready'} ({url})")


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, subprocess.CalledProcessError, OSError) as error:
        print(f"error: {error}", file=sys.stderr)
        sys.exit(1)
