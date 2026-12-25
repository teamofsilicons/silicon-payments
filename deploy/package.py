#!/usr/bin/env python3
"""Package the native ARM64 API and the built site for deploy/install.py.

    cargo zigbuild --release --target aarch64-unknown-linux-gnu.2.34 -p silicon-payments-server --bin payments-api
    (cd web && pnpm exec vite build)
    python3 deploy/package.py /path/to/caddy_2.11.7_linux_arm64.tar.gz
"""
import hashlib, json, shutil, sys, tarfile
from pathlib import Path

root = Path(__file__).resolve().parent.parent
out = root / "artifacts/production"; bundle = out / "bundle"
if bundle.exists(): shutil.rmtree(bundle)
(bundle / "bin").mkdir(parents=True)
shutil.copy2(root / "target/aarch64-unknown-linux-gnu/release/payments-api", bundle / "bin/payments-api")
shutil.copytree(root / "web/dist", bundle / "web")
with tarfile.open(sys.argv[1]) as archive:
    archive.extract("caddy", bundle / "bin", filter="data")
shutil.copy2(root / "deploy/install.py", bundle / "install.py")
# shortcut: the repository has no commits yet, so a release is named by the hash of what is in it; use the git commit once there is one.
digest = hashlib.sha1()
for item in sorted(p for p in bundle.rglob("*") if p.is_file()):
    digest.update(str(item.relative_to(bundle)).encode() + b"\0" + item.read_bytes())
revision = digest.hexdigest()
(bundle / "build.json").write_text(json.dumps({"revision": revision, "architecture": "aarch64"}) + "\n")
path = out / (revision + ".tar.gz")
with tarfile.open(path, "w:gz") as archive:
    for item in sorted(bundle.iterdir()): archive.add(item, arcname=item.name)
sha256 = hashlib.file_digest(path.open("rb"), "sha256").hexdigest()
(out / "release.json").write_text(json.dumps({"revision": revision, "sha256": sha256, "archive": path.name}) + "\n")
print(json.dumps({"revision": revision, "sha256": sha256, "archive": path.name}))
