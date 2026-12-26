#!/usr/bin/env python3
"""Install a checksum-verified release on the dedicated Payments AL2023 host.

Adapted from silicon-contacts/deploy/install.py. --environment is "production" since 2026-12-25, when the live
Razorpay keys went into the runtime secret. "staging" is only for test keys, and each refuses the other's keys.
"""
import argparse, base64, fcntl, hashlib, json, os, pwd, re, subprocess, tarfile, time
from pathlib import Path
from urllib.parse import urlsplit, unquote
from urllib.request import urlopen

def run(*args, **kw):
    kw.setdefault('check',True)
    return subprocess.run(args,**kw)

def write(path, body, mode=0o644):
    path=Path(path);path.parent.mkdir(parents=True,exist_ok=True)
    path.write_text(body);path.chmod(mode)

def sql(query):
    return run('runuser','-u','postgres','--','psql','-d','postgres','-v','ON_ERROR_STOP=1','-At',input=query,text=True,capture_output=True).stdout.strip()

def install(a):
    if os.geteuid()!=0 or not re.fullmatch(r'[0-9a-f]{40}',a.revision):raise ValueError('Root and full source revision required')
    if not re.fullmatch(r'[a-z0-9.-]+',a.bucket) or not re.fullmatch(r'[a-z0-9-]+',a.region):raise ValueError('Invalid bucket or region')
    digest=hashlib.sha256()
    with open(a.archive,'rb') as f:
        for chunk in iter(lambda:f.read(1024*1024),b''):digest.update(chunk)
    if digest.hexdigest()!=a.sha256:raise ValueError('Archive checksum mismatch')
    run('cloud-init','status','--wait')
    # Everything that can be wrong with the secret is found before anything on the host changes.
    secret=json.loads(json.loads(subprocess.check_output(['aws','secretsmanager','get-secret-value','--region',a.region,'--secret-id',a.secret]))['SecretString'])
    if any(not secret.get(k) for k in ['PAYMENTS_DATABASE_URL','PAYMENTS_APP_SECRET','PAYMENTS_ENCRYPTION_KEY']):raise ValueError('Incomplete runtime secret')
    if a.environment!='production' and not secret.get('RAZORPAY_KEY_ID','rzp_test_').startswith('rzp_test_'):raise ValueError('Live Razorpay keys need --environment production')
    if a.environment=='production' and not (secret.get('RAZORPAY_KEY_ID','').startswith('rzp_live_') and all(secret.get(k) for k in ['RAZORPAY_KEY_SECRET','RAZORPAY_WEBHOOK_SECRET','PAYMENTS_GSTIN','PAYMENTS_LEGAL_NAME','PAYMENTS_ADDRESS'])):raise ValueError('Production needs the live Razorpay keys, the webhook secret, and the GSTIN, legal name and address printed on invoices')
    release=Path('/opt/payments/releases')/a.revision
    if release.exists():raise ValueError('Immutable release already exists')
    release.mkdir(parents=True)
    with tarfile.open(a.archive) as t:
        for member in t.getmembers():
            if not (member.isfile() or member.isdir()) or member.name.startswith('/') or '..' in Path(member.name).parts:
                raise ValueError('Unsafe release archive member')
        t.extractall(release)
    if json.loads((release/'build.json').read_text())['revision']!=a.revision:raise ValueError('Source revision mismatch')
    run('chmod','-R','a+rX',str(release))
    run('chmod','755','/opt/payments','/opt/payments/releases')
    for user in ['payments','payments-caddy']:
        try:pwd.getpwnam(user)
        except KeyError:run('useradd','--system','--home-dir','/var/lib/'+user,'--create-home','--shell','/sbin/nologin',user)
    if len(base64.b64decode(secret['PAYMENTS_ENCRYPTION_KEY']))!=32:raise ValueError('Invalid encryption key')
    db=urlsplit(secret['PAYMENTS_DATABASE_URL'])
    if db.scheme!='postgres' or db.hostname!='127.0.0.1' or db.path!='/payments' or db.username!='payments' or not db.password:raise ValueError('Expected dedicated loopback Payments database')
    # Every address is the server's own default (crates/server/src/endpoints.rs).
    env={**secret,'PAYMENTS_BIND':'127.0.0.1:8860','PAYMENTS_DRAIN_SECONDS':'0','PAYMENTS_ENVIRONMENT':a.environment,'PAYMENTS_DELIVERY':'live','PAYMENTS_ADMINS':a.admins,'PAYMENTS_LOG':'info','RUST_LOG':'info'}
    def quote(value):
        if any(c in value for c in '\r\n\0'):raise ValueError('Invalid environment value')
        return '"'+value.replace('\\','\\\\').replace('"','\\"')+'"'
    # An earlier release needs its own settings back (deploy/README.md).
    if Path('/etc/payments/api.env').exists():write('/etc/payments/api.env.previous',Path('/etc/payments/api.env').read_text(),0o600)
    write('/etc/payments/api.env',''.join(k+'='+quote(v)+'\n' for k,v in env.items()),0o600)
    if not Path('/var/lib/pgsql/data/PG_VERSION').exists():run('postgresql-setup','--initdb')
    write('/var/lib/pgsql/data/pg_hba.conf','local all all peer\nhost all all 127.0.0.1/32 scram-sha-256\nhost all all ::1/128 scram-sha-256\n',0o600)
    run('systemctl','enable','--now','postgresql')
    run('systemctl','reload','postgresql')
    if sql("SELECT 1 FROM pg_roles WHERE rolname='payments'")!='1':
        sql("CREATE ROLE payments LOGIN PASSWORD '"+unquote(db.password).replace("'","''")+"'")
    if sql("SELECT 1 FROM pg_database WHERE datname='payments'")!='1':run('runuser','-u','postgres','--','createdb','-O','payments','payments')
    backups=Path('/var/lib/payments/backups');backups.mkdir(exist_ok=True);backups.chmod(0o700)
    stamp=time.strftime('%Y%m%dT%H%M%SZ',time.gmtime())
    backup=backups/(stamp+'.dump')
    with backup.open('wb') as f:run('runuser','-u','postgres','--','pg_dump','-Fc','payments',stdout=f)
    run('aws','s3','cp',str(backup),f's3://{a.bucket}/backups/predeploy-{stamp}.dump','--region',a.region,'--only-show-errors')
    current=Path('/opt/payments/current')
    if current.is_symlink():write('/opt/payments/previous-release',str(current.resolve())+'\n',0o600)
    next_link=Path('/opt/payments/current.next');next_link.unlink(missing_ok=True);next_link.symlink_to(release);os.replace(next_link,current)
    try:activate(a)
    except Exception:
        run('systemctl','stop','payments-api','payments-caddy',check=False)
        print('Activation failed. Services stopped; inspect the schema and pre-deploy backup before recovery.')
        raise

def activate(a):
    run('install','-d','-m','755','/etc/payments-caddy')
    write('/etc/systemd/system/payments-api.service','''[Unit]
Description=Silicon Payments API
After=network-online.target postgresql.service
Wants=network-online.target
[Service]
User=payments
Group=payments
WorkingDirectory=/opt/payments/current
EnvironmentFile=/etc/payments/api.env
ExecStartPre=/opt/payments/current/bin/payments-api migrate
ExecStart=/opt/payments/current/bin/payments-api serve
Restart=on-failure
RestartSec=3
TimeoutStopSec=45
NoNewPrivileges=true
PrivateTmp=true
ProtectHome=true
ProtectSystem=strict
UMask=0077
[Install]
WantedBy=multi-user.target
''')
    write('/etc/payments-caddy/Caddyfile','''{
    email lords@teamofsilicons.com
}
backend.payments.teamofsilicons.com {
    encode zstd gzip
    header Strict-Transport-Security "max-age=31536000"
    reverse_proxy 127.0.0.1:8860
}
''')
    write('/etc/systemd/system/payments-caddy.service','''[Unit]
Description=Silicon Payments HTTPS
After=network-online.target
Wants=network-online.target
[Service]
User=payments-caddy
Group=payments-caddy
Environment=HOME=/var/lib/payments-caddy
ExecStart=/opt/payments/current/bin/caddy run --config /etc/payments-caddy/Caddyfile --adapter caddyfile
ExecReload=/opt/payments/current/bin/caddy reload --config /etc/payments-caddy/Caddyfile --adapter caddyfile
Restart=on-failure
AmbientCapabilities=CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_BIND_SERVICE
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=strict
ReadWritePaths=/var/lib/payments-caddy
[Install]
WantedBy=multi-user.target
''')
    write('/usr/local/sbin/payments-backup',f'''#!/bin/sh
set -eu
umask 077
stamp=$(date -u +%Y%m%dT%H%M%SZ)
path=/var/lib/payments/backups/$stamp.dump
find /var/lib/payments/backups -name '*.dump' -mmin +360 -delete
runuser -u postgres -- pg_dump -Fc payments > "$path"
aws s3 cp "$path" s3://{a.bucket}/backups/$stamp.dump --region {a.region} --only-show-errors
''',0o700)
    write('/etc/systemd/system/payments-backup.service','[Unit]\nDescription=Back up Payments\nAfter=postgresql.service\n[Service]\nType=oneshot\nExecStart=/usr/local/sbin/payments-backup\n')
    write('/etc/systemd/system/payments-backup.timer','[Unit]\nDescription=Hourly Payments backup\n[Timer]\nOnCalendar=hourly\nPersistent=true\n[Install]\nWantedBy=timers.target\n')
    run('/opt/payments/current/bin/caddy','validate','--config','/etc/payments-caddy/Caddyfile','--adapter','caddyfile')
    run('systemctl','daemon-reload')
    run('systemctl','enable','--now','payments-backup.timer')
    run('systemctl','enable','payments-api','payments-caddy')
    run('systemctl','restart','payments-api')
    for _ in range(45):
        try:
            with urlopen('http://127.0.0.1:8860/readyz',timeout=3) as response:
                if response.status==200:break
        except Exception:pass
        time.sleep(2)
    else:raise RuntimeError('Payments readiness failed')
    run('systemctl','restart','payments-caddy')
    print('Payments installed. Verify public HTTPS and authenticated flows.')

if __name__=='__main__':
    parser=argparse.ArgumentParser()
    for name in ['archive','sha256','revision','secret','bucket']:parser.add_argument('--'+name,required=True)
    parser.add_argument('--region',default='us-east-2');parser.add_argument('--environment',default='staging',choices=['staging','production']);parser.add_argument('--admins',required=True)
    args=parser.parse_args();os.umask(0o077)
    with open('/run/lock/payments-deploy.lock','a+') as lock:
        fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        install(args)
