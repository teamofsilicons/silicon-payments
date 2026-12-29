# The server as pods

Last updated: 2026-12-29

A pod is one running copy of the server. There can be several at once, and each can stop at any moment. This folder holds the proof that this works. [`Dockerfile`](../../Dockerfile) builds the image, and [`deploy/pod.yaml`](../pod.yaml) says what a pod needs. The live server runs this way too: [deploy/README.md](../README.md).

## Test it

Needs Docker and Python 3. No key, no account and no other service: `standin.py` answers for all of them.

```sh
docker build -t silicon-payments-pod .
bash deploy/pods/test.sh silicon-payments-pod
```

Every check prints PASS or FAIL with its numbers, and one FAIL makes the script fail. `LOGS=folder` keeps the logs of the copies. `test.sh` never builds an image: it runs all the tests here against the one it is given, and ends with 0 only if every one ran and passed. Each can also be started alone, in the same way. `can-it-fail.sh` proves that a copy whose claims don't work is noticed. Everything the scripts start has a name that begins with `silicon-payments-` and is removed at the end.

What `two-copies.sh` checks:

1. What one copy saves, the other reads. A sign-in works at both, also when both refresh it at the same moment.
2. Live connections: Payments has none, so this is left out.
3. Timed work happens once: renewals, auto top-ups, webhooks, notifications, the daily check. Also when a copy is killed in the middle of a charge.
4. One copy is told to stop in the middle of requests. None fails, nothing is lost or done twice.
5. Both start again with nothing kept, and everything is there.
6. Razorpay tells both copies about the same payment at the same moment. The money is added once.

What `api-test.sh` checks: the list of routes is read from the code, so a route without a test fails it. Files that end in `_tests.rs` hold only tests and are left out. Each one is called without a sign-in, with somebody else's, with wrong input, and then rightly; each change also without an `Idempotency-Key`, twice with the same one, and with the same one for another change. It covers Razorpay's messages, webhooks to a seller whose server fails first, every step of the timed work, refunds that stop halfway, and at the end the daily check: the books have to add up.

What `crash.sh` checks: there is one copy, and it is killed with SIGKILL while it handles a payment message, after a customer paid and before anybody told us, while a renewal is charged, and while a refund is sent. A new one starts with only the database. No money is added, charged or sent back twice, and what never arrived is found or named by the daily check.

What `daily-check.sh` checks: two copies go through two weeks, with their clocks and Razorpay's moved together. Whatever an admin does with Check Now, the check after midnight UTC sees the whole day before: pressed at noon, pressed twice, pressed just before midnight and saved after it, and pressed while that check runs. A payment made after the click is found each time, and what was seen of a day that still went on is marked as a part of it. A payment that begins just before midnight and is captured an hour, a day or almost five days after the check is found by the next one, and counted once.

What `old-data.sh` checks: a database made with the migrations 0001 to 0004, with rows in every table, is migrated twice. Every sign-in ends once (0007), a browser's saved answers are copied to its account (0008), and every other old row stays the same, and the server can still open the old sign-ins, bank details and webhook secrets.

## What the server does by itself after starting

At once, and then every 30 seconds:

- renews due subscriptions, from the balance or by **charging the approved card or UPI at Razorpay**
- adds due auto top-ups, by **charging at Razorpay**
- adds the money of payments whose confirmation never arrived, and ends approvals nobody needs any more, both at Razorpay
- sends waiting **webhooks to sellers**, and waiting notifications through Silicon Ting and **by email**
- writes the reminders for tomorrow's renewals and top-ups, fills monthly budgets, closes old requests and checkouts, forgets sign-ins nobody finished
- once a day, after midnight UTC, compares our records of the day before with Razorpay's
- once at the start, registers its notification types at Silicon Ting

With `PAYMENTS_TIMER=off` it does none of this, and says so in one line of its log. It then only acts when somebody asks it something.

## Start a practice copy on real data

1. Restore the copy into its own database, never the live one, and run `/server migrate` on it.
2. Start `/server serve` with `PAYMENTS_ENVIRONMENT=staging` and `PAYMENTS_TIMER=off`. Outside production it refuses a live Razorpay key, and `/v1/dev/*` exists only in development.
3. Give it no real secret but the address of its own database. Every name under `practice_stand_ins` in [`pod.yaml`](../pod.yaml) gets a made-up value. `PAYMENTS_ENCRYPTION_KEY` has to be 32 random bytes as base64 (`openssl rand -base64 32`), and `RAZORPAY_KEY_ID` must not start with `rzp_live_`. The others can be any text.
4. Look for the line `PAYMENTS_TIMER is off` in its log. Without that line, stop it.
5. What is sealed in the database can't be read there, and that is intended: sign-ins, bank details, webhook secrets and the saved answers to an `Idempotency-Key`. Whoever needs one gets `sealed_with_another_key`, or for a sign-in "Sign in again", and what is saved stays as it is. Nobody can sign in either, because Silicon Accounts doesn't know the made-up app secret.

`practice.sh` proves this: a copy with due work and the timer off changes nothing in the database and calls nobody for more than two passes, and the same copy with the timer on does. A copy with a made-up key gets ready, answers cleanly, and never writes over a value it can't open. With the right key everything can be read again.

## Run two copies yourself

```sh
NAME=silicon-payments-mine; . deploy/pods/stack.sh   # only defines functions
clean_up; start_network; start_postgres; migrate; start_standin; start_copy 1; start_copy 2
docker port silicon-payments-mine-copy-1             # where the first one answers
clean_up
```

## How it works

- The tests use Postgres 18, and only over TLS: `sslmode=verify-full` with the certificate at `/certificates/rds.pem`, as in production. A certificate from somebody else, or for another name, is refused.
- `/server migrate` changes the database, once, before new copies start. `/server serve` never does. A copy that finds an old database is not ready, and becomes ready as soon as `migrate` has run.
- Nothing is kept in memory that another copy would need. Requests that must not overlap meet at a row lock in Postgres. What has to wait for another service meets at a row in `leases` instead, so nobody holds a database connection while waiting.
- Every copy runs the timed work every 30 seconds, and a lock lets one do a pass at a time. That only saves work. Each step that takes money or sends something claims its row first, so it is also right without the lock (`crates/server/src/worker.rs`).
- A charge nobody is there to confirm has three guards: the subscription's row lock, a unique `charge_key` in our database, and a receipt that Razorpay takes only once.
- On `SIGTERM`: `/readyz` says 503, requests are still taken for `PAYMENTS_DRAIN_SECONDS`, what runs is finished, and the copy leaves within 25 seconds.

## What surprises people

- **Stop the old server before the first pod starts.** A server from before this change does its timed work without these claims, so the two could charge or send something twice. It also changes the database itself when it starts, and refuses to start on one that a newer version has changed.
- **A copy that is killed leaves its work as it was.** A change it was making with an `Idempotency-Key` stays `in_progress` for that key. A webhook or notification it was sending is sent again after 2 minutes, so the seller can see the same event id twice. A charge is never asked for again: a renewal waits 3 days for it and then becomes past due, and an auto top-up is left out that month.
- An email that was sent but not written down is sent twice. Silicon Ting knows the key and drops the second one; Postmark has no such key.
- `migrate` of an older version leaves newer changes alone, so going back a version works from this version on.
- 5 database connections are enough, and 2 are the least: a pass of the timed work holds one for its lock. When all are busy for 5 seconds the answer is 503 `busy`, and when they stay busy for 3 seconds `/readyz` says 503.
- The copies in these tests run as `development`, because only then `/v1/dev/tick` exists and services can be reached without https. The image itself is `production` unless told otherwise, and then refuses to start without live keys.
