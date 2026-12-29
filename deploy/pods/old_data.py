"""The checks of old-data.sh. The old database is made with the files 0001 to 0004 alone. Its rows come from a database that
the server filled itself, so sign-ins, bank details and secrets are sealed as they really are; tables that stay empty get a
made-up row. Then the image migrates it, twice, and serves from it."""
import glob
import hashlib
import hmac
import json
import subprocess

from filled import DETAILS, SAVED, SECRET, TOPUP, old, one, rita, standin
from pods import HERE, NAME, Server, check, check_log_lines, docker, finish, inside, sql, stack

LAST_OLD = 4  # the newest migration the live server had when this was written
sql("INSERT INTO budgets(id,balance_id,holder,kind,cadence,amount_cents,period,created_at,updated_at) SELECT 'bud_old',id,'holder','shared','monthly',500,'2026-01',1,1 FROM balances LIMIT 1;"
    "INSERT INTO app_funds(balance_id,app_id,updated_at) SELECT id,'shop',1 FROM balances LIMIT 1;"
    "INSERT INTO products(id,app_id,mode,name,cents,kind,created_at) VALUES('prd_old','shop','live','Credits',500,'one_time',1),('prd_demo','demo:x','test','1,000 credits',500,'one_time',1);"
    "INSERT INTO refunds(id,payment_id,app_id,mode,cents,fee_cents,by_kind,by,created_at) SELECT 'ref_old',id,app_id,mode,1,0,'app','shop',1 FROM payments LIMIT 1;"
    "INSERT INTO requests(id,silicon,balance_id,kind,cents,status,created_at,expires_at) SELECT 'req_old','holder',id,'money',100,'closed',1,2 FROM balances LIMIT 1;"
    "INSERT INTO reconciliations(day,ok,report,created_at) VALUES('2026-01-01',true,'{\"ok\": true, \"text\": \"ü€😀\"}',1);"
    "INSERT INTO rzp_events VALUES('evt_old','payment.captured',1); INSERT INTO rzp_revocations(token_id,customer_id,created_at) VALUES('token_old','cust_old',1);"
    "INSERT INTO fx_rates VALUES('2026-01-01','INR',83.123456789012) ON CONFLICT DO NOTHING")


def admin(database, command):
    """Runs a shell command next to Postgres."""
    return docker("exec", f"{NAME}-postgres", "bash", "-euo", "pipefail", "-c", f"export PGHOST=127.0.0.1 PGUSER=postgres PGDATABASE={database} PGOPTIONS='-c client_min_messages=warning'; {command}")


admin("postgres", "createdb old")
for file in sorted(glob.glob(f"{HERE}/../../migrations/*.sql"))[:LAST_OLD]:
    sql(open(file).read(), "old")
# Their entries in the list of migrations, exactly as this server writes them.
admin("payments", "pg_dump -t _sqlx_migrations | psql -qX -v ON_ERROR_STOP=1 -d old")
sql(f"DELETE FROM _sqlx_migrations WHERE version>{LAST_OLD}", "old")
columns = json.loads(sql("SELECT json_object_agg(t,c) FROM (SELECT table_name t,string_agg(quote_ident(column_name),',' ORDER BY ordinal_position) c FROM information_schema.columns WHERE table_schema='public' AND table_name<>'_sqlx_migrations' GROUP BY 1) x", "old"))
for table, names in columns.items():
    admin("old", f'psql -qX -d payments -c "COPY (SELECT {names} FROM {table}) TO STDOUT" | psql -qX -v ON_ERROR_STOP=1 -c "SET session_replication_role=replica" -c "COPY {table}({names}) FROM STDIN"')
sql("SELECT setval(pg_get_serial_sequence('earnings','id'),1000),setval(pg_get_serial_sequence('deliveries','seq'),1000),setval(pg_get_serial_sequence('outbox','id'),1000),setval(pg_get_serial_sequence('history','id'),1000),setval(pg_get_serial_sequence('reconciliations','id'),1000)", "old")


# The answer rita got, as it was kept then. This server keeps it under her account; the one before kept a browser's under its sign-in.
SIGN_IN = hashlib.sha256(rita.token.encode()).hexdigest()
sql(f"UPDATE operations SET scope='{SIGN_IN}' WHERE scope='account:{rita.uuid}' AND key='practice-topup'", "old")


def everything():
    """Every row of every old table, in its old columns."""
    return {table: sorted(admin("old", f'psql -qX -c "COPY (SELECT {names} FROM {table}) TO STDOUT"').splitlines()) for table, names in columns.items()}


def shape(database):
    return [line for line in admin(database, "pg_dump --schema-only").splitlines() if not line.startswith(("\\restrict", "\\unrestrict", "--"))]


print("\n--- A database with the migrations 0001 to 0004")
before = everything()
check("It has rows in every table", len(before) == 26 and all(before.values()), f"{len(before)} tables, {sum(map(len, before.values()))} rows, empty: {[t for t, r in before.items() if not r]}")
OLD = "DATABASE=old; DATABASE_URL=$(address postgres rds.pem); "
changes = [json.loads(subprocess.run(["bash", "-c", f'. "{HERE}/stack.sh"; {OLD} migrate 2>&1'], check=True, capture_output=True, text=True).stdout.splitlines()[-1])["changes"] for _ in "ab"]
check("migrate makes the five changes it misses, and the second time none", changes == [5, 0], changes)
after = everything()
# `revoked` is the last column a session had then. Every sign-in ends once (0007), and that is the only thing that changes.
ended = sorted(row.rsplit("\t", 1)[0] + "\tt" for row in before["sessions"])
check("Every sign-in has ended, and nothing else of it changed", after["sessions"] == ended != before["sessions"], f"{len(ended)} sign-ins")
# Her browser's saved answer is copied to her account (0008), and that is the only row that comes.
copied = sorted([*before["operations"], *(f"account:{rita.uuid}\t" + row.split("\t", 1)[1] for row in before["operations"] if row.startswith(SIGN_IN))])
check("A browser's saved answers now belong to the account too", after["operations"] == copied and len(copied) == len(before["operations"]) + 1, f"{len(before['operations'])} answers, then {len(after['operations'])}")
same = {t: rows for t, rows in after.items() if t not in ("sessions", "operations")}
check("Every other old row is the same, to the last character, and none came or went", all(before[t] == rows for t, rows in same.items()) and len(same) == len(before) - 2, [t for t in same if before[t] != after[t]] or f"{sum(map(len, same.values()))} rows")
check("It now has the same tables, columns, indexes and rules as a new one", shape("old") == shape("payments"), f"{len(shape('old'))} lines")
check("Every session belongs to Team of Silicons' own Accounts, where all of them were made", sql("SELECT string_agg(DISTINCT accounts,',') FROM sessions", "old") == "https://backend.accounts.teamofsilicons.com")

print("\n--- The server on it")
stack(OLD + 'start_practice right-key -e PAYMENTS_ENCRYPTION_KEY="$TEST_ENCRYPTION_KEY"')
stack(OLD + "start_practice wrong-key")
standin.reset()
_, *gone = inside(("right-key", "GET", "/readyz", 30), *[("right-key", "GET", "/v1/balance", 0, {"authorization": f"Bearer {u.token}"}, "") for u in (rita, old)])
gone = [json.loads(body or "{}").get("error", {}).get("code") for _, body in gone]
check("Whoever comes with an old sign-in is asked to sign in again, and Accounts is not asked", gone == ["session_expired"] * 2 and not standin.log("https"), gone)
# What was sealed before has to open all the same, so from here this test takes that end back.
sql("UPDATE sessions SET revoked=false", "old")
asked = ("GET", "/v1/balance", 0, {"authorization": f"Bearer {rita.token}"}, "")
ready, right, ready_too, wrong = inside(("right-key", "GET", "/readyz", 30), ("right-key", *asked), ("wrong-key", "GET", "/readyz", 30), ("wrong-key", *asked))
hosts = {e.get("host") for e in standin.log("https")}
check("An old sign-in is found and opened: the server goes on to ask the real Accounts, which isn't there in this network. With another key it doesn't get that far",
      ready[0] == ready_too[0] == 200 and right[0] in (502, 503) and "backend.accounts.teamofsilicons.com" in hosts and wrong[0] == 401, f"{right[0]}, asked {hosts}, other key {wrong[0]}")
# Here Accounts is the stand-in, under another address.
sql("UPDATE sessions SET accounts='http://standin:9000'", "old")
stack(OLD + "start_copy 3 -e PAYMENTS_TIMER=off")
three = Server("copy-3")
assert three.ready()
answers = [three.get("/v1/balance", token=u.token) for u in (rita, old)]
check("Old sign-ins can still be opened: one that is still good, and one that has to be refreshed first", [a.status for a in answers] == [200, 200], [a.status for a in answers])
listed = three.get("/v1/admin/list/payouts", token=three.sign_in("admin").token).body["items"][0]
check("The bank details of the seller and of the old payout can be read", three.get("/v1/apps/shop/payout-details", proof="shop").body["details"]["legal_name"] == "Shop LLP" and listed["details"] == DETAILS)
same = three.post("/v1/topups", TOPUP, token=three.sign_in("rita").token, key="practice-topup")
check("An answer saved for an Idempotency-Key is given again, also after signing in again", same.headers.get("idempotent-replayed") == "true" and same.body == SAVED["topup"].body, same.status)
standin.reset()
assert three.post("/v1/dev/tick", timeout=90).status == 200
hooks = standin.log("webhook")
signed = all(h["signature"] == "v1=" + hmac.new(SECRET.encode(), f"{h['timestamp']}.{h['body']}".encode(), hashlib.sha256).hexdigest() for h in hooks)
check("A webhook that waited is sent, signed with the old secret", hooks and signed, f"{len(hooks)} webhooks")
state = sql("SELECT status||' '||(period_end>extract(epoch FROM now()))::text FROM subscriptions", "old")
check("The old due renewal is paid, with one charge for it and one for the auto top-up", state == "active true" and len(standin.log("charge")) <= 2 and sql("SELECT count(*) FROM topups WHERE charge_key IS NOT NULL", "old") == str(len(standin.log("charge"))), f"{state}, {len(standin.log('charge'))} charges")
check_log_lines([line for name in ("copy-3", "right-key", "wrong-key") for line in docker("logs", f"{NAME}-{name}").splitlines()], allowed=("A saved value can't be opened",))
finish()
