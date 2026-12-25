#!/usr/bin/env python3
"""Puts the live Razorpay keys from .env into the runtime secret. A person runs this: python3 deploy/live_keys.py

It changes nothing on the running server, which reads the secret only when a release is installed. It never prints a key.
The webhook secret is made here once and copied to the clipboard, to be pasted into Razorpay's dashboard. Running it again
keeps that webhook secret. Secrets Manager keeps the version before as AWSPREVIOUS.
"""
import base64, json, re, secrets, subprocess, sys, urllib.error, urllib.request
from pathlib import Path

SECRET = "silicon-payments/production/runtime"
AWS = ["aws", "--profile", "silicon-deployment", "--region", "us-east-2", "secretsmanager"]


def aws(*args, given=None):
    done = subprocess.run([*AWS, *args], input=given, text=True, capture_output=True)
    if done.returncode:
        sys.exit(f"AWS refused: {done.stderr.strip()}\nIf the sign-in has expired: aws sso login --profile silicon-deployment")
    return done.stdout


def next_secret(now, env):
    """The runtime secret with the live keys in it, and everything else as it was."""
    key, password = env.get("RAZORPAY_LIVE_KEY_ID", ""), env.get("RAZORPAY_LIVE_KEY_SECRET", "")
    if not key.startswith("rzp_live_") or not password:
        raise ValueError("RAZORPAY_LIVE_KEY_ID (rzp_live_…) and RAZORPAY_LIVE_KEY_SECRET must be set in .env")
    return {**now, "RAZORPAY_KEY_ID": key, "RAZORPAY_KEY_SECRET": password, "RAZORPAY_WEBHOOK_SECRET": now.get("RAZORPAY_WEBHOOK_SECRET") or secrets.token_urlsafe(32)}


def main():
    text = (Path(__file__).resolve().parent.parent / ".env").read_text()
    env = {k: v.strip().strip("\"'") for k, v in re.findall(r"^([A-Z_]+)=(.*)$", text, re.M)}
    now = json.loads(json.loads(aws("get-secret-value", "--secret-id", SECRET, "--output", "json"))["SecretString"])
    new = next_secret(now, env)
    # Reads one payment, only to know that Razorpay accepts the pair before it is stored.
    login = base64.b64encode(f"{new['RAZORPAY_KEY_ID']}:{new['RAZORPAY_KEY_SECRET']}".encode()).decode()
    try:
        urllib.request.urlopen(urllib.request.Request("https://api.razorpay.com/v1/payments?count=1", headers={"authorization": f"Basic {login}", "user-agent": "silicon-payments"}), timeout=20).close()
    except urllib.error.HTTPError as error:
        sys.exit(f"Razorpay did not accept the live keys ({error.code}). Nothing was changed.")
    # An unpaid $1 order costs nothing and says whether this account may take cards from outside India.
    abroad = "yes"
    try:
        order = urllib.request.Request("https://api.razorpay.com/v1/orders", json.dumps({"amount": 100, "currency": "USD"}).encode(), {"authorization": f"Basic {login}", "content-type": "application/json", "user-agent": "silicon-payments"})
        urllib.request.urlopen(order, timeout=20).close()
    except urllib.error.HTTPError as error:
        abroad = "no: " + str(json.loads(error.read()).get("error", {}).get("description", error.code))
    aws("put-secret-value", "--secret-id", SECRET, "--secret-string", "file:///dev/stdin", given=json.dumps(new))
    subprocess.run(["pbcopy"], input=new["RAZORPAY_WEBHOOK_SECRET"], text=True, check=True)
    print("Razorpay accepted the live keys, and they are stored. The live site has not changed yet.")
    print(f"Payments in dollars switched on: {abroad}")
    print("The webhook secret is on your clipboard, ready to paste into Razorpay.")


if __name__ == "__main__":
    test = {"RAZORPAY_LIVE_KEY_ID": "rzp_live_x", "RAZORPAY_LIVE_KEY_SECRET": "y"}
    kept = next_secret({"A": "1", "RAZORPAY_KEY_ID": "rzp_test_x", "RAZORPAY_WEBHOOK_SECRET": "w"}, test)
    assert kept == {"A": "1", "RAZORPAY_KEY_ID": "rzp_live_x", "RAZORPAY_KEY_SECRET": "y", "RAZORPAY_WEBHOOK_SECRET": "w"}
    assert len(next_secret({}, test)["RAZORPAY_WEBHOOK_SECRET"]) > 30
    main()
