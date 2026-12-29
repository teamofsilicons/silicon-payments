# Already run on 2026-12-25. Kept as a record: don't run it again. BUCKET, OLD_DATABASE and ADMIN_ID stand for the real names, which are not public.
# Real money: keep the test database under another name, install as production on an empty one, and go back by itself if that fails.
set -eu
REV=5b3cc5b2719ddda79b047585777ad2b5790f178b; SHA=6d8989720018ca4ae572df3b545fea3e7b25207a69d36edecbf81de2c7550ab6; BUCKET=BUCKET; OLD=OLD_DATABASE
W=$(mktemp -d /root/payments-release.XXXX); cd $W
q(){ runuser -u postgres -- psql -d "$1" -v ON_ERROR_STOP=1 -At -c "$2"; }
back(){ code=$?; if [ $code -ne 0 ]; then set +e; echo "FAILED ($code): going back to the test server"; systemctl stop payments-api || true
  if [ "$(q postgres "select 1 from pg_database where datname='$OLD'")" = 1 ]; then
    [ "$(q postgres "select 1 from pg_database where datname='payments'")" != 1 ] || q postgres "alter database payments rename to payments_failed_switch_$(date +%s)"
    q postgres "alter database $OLD rename to payments"; fi
  rm -rf /opt/payments/releases/$REV
  cp -p $W/api.env.before /etc/payments/api.env; ln -sfn "$(cat $W/current.before)" /opt/payments/current; systemctl restart payments-api payments-caddy; sleep 4; curl -s http://127.0.0.1:8860/healthz; fi; rm -rf $W; }
aws secretsmanager get-secret-value --region us-east-2 --secret-id silicon-payments/production/runtime --query SecretString --output text | python3 -c 'import sys,json; d=json.load(sys.stdin); assert d["RAZORPAY_KEY_ID"].startswith("rzp_live_") and d.get("RAZORPAY_WEBHOOK_SECRET"), "live keys or webhook secret missing"; print("live keys are in the secret")'
test ! -e /opt/payments/releases/$REV
test -z "$(q postgres "select 1 from pg_database where datname='$OLD'")"
aws s3 cp s3://$BUCKET/releases/$REV.tar.gz release.tar.gz --region us-east-2 --only-show-errors; echo "$SHA  release.tar.gz" | sha256sum -c -; tar xzf release.tar.gz install.py
cp -p /etc/payments/api.env $W/api.env.before; readlink -f /opt/payments/current > $W/current.before; trap back EXIT
echo "test data: $(q payments "select (select count(*) from balances)||' balances, '||(select count(*) from topups)||' top-ups, '||(select count(*) from payments where mode='live')||' live payments'")"
ADMIN=$(q payments "select uuid from identities where public_id='ADMIN_ID'"); test ${#ADMIN} -ge 32
systemctl stop payments-api
runuser -u postgres -- pg_dump -Fc payments > /var/lib/payments/before-real-money.dump; chmod 600 /var/lib/payments/before-real-money.dump
aws s3 cp /var/lib/payments/before-real-money.dump s3://$BUCKET/backups/before-real-money.dump --region us-east-2 --only-show-errors
q postgres "alter database payments rename to $OLD"
python3 install.py --archive $W/release.tar.gz --sha256 $SHA --revision $REV --secret silicon-payments/production/runtime --bucket $BUCKET --environment production --admins "$ADMIN" 2>$W/err || { tail -2 $W/err | cut -c1-300; false; }
curl -fs http://127.0.0.1:8860/v1/meta | python3 -c 'import sys,json; k=json.load(sys.stdin)["razorpay_key_id"]; assert k.startswith("rzp_live_"); print("server runs on", k[:9])'
echo "new database: $(q payments "select (select count(*) from balances)||' balances, '||(select count(*) from topups)||' top-ups, '||(select count(*) from _sqlx_migrations where success)||' migrations'")"
trap - EXIT; rm -rf $W; set +e  # it is up on real money and an empty database: from here nothing goes back by itself
echo "webhook without a signature: $(curl -s -o /dev/null -w '%{http_code}' -X POST -d '{}' http://127.0.0.1:8860/v1/razorpay/webhook)"
readlink -f /opt/payments/current; sleep 6; systemctl is-active payments-api payments-caddy payments-backup.timer
journalctl -u payments-api --since -1min --no-pager -o cat | sed -E 's/\x1b\[[0-9;]*m//g' | cut -c1-200 | tail -8
