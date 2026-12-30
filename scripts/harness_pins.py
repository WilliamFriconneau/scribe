#!/usr/bin/env python3
"""Refresh the pinned data of the harness catalogue from the npm registry.

Usage: scripts/harness_pins.py <id> <npm-package> <version> [out-dir]

It writes a lock file (`npm install --package-lock-only --ignore-scripts`, so nothing
runs) and prints the registry data to paste in `known.json`: integrity of the
root package, publication time and the download size per platform. The result is
reviewed by a person; the server never calls this script.
"""
import json, os, subprocess, sys, tempfile, urllib.request

HARNESS, PACKAGE, VERSION = sys.argv[1:4]
OUT = sys.argv[4] if len(sys.argv) > 4 else "crates/server/assets/harness/locks"
REGISTRY = "https://registry.npmjs.org/"

with tempfile.TemporaryDirectory() as tmp:
    manifest = {"name": f"scribe-harness-{HARNESS}", "version": "0.0.0", "private": True,
                "dependencies": {PACKAGE: VERSION}}
    with open(os.path.join(tmp, "package.json"), "w") as f:
        json.dump(manifest, f)
    subprocess.run(["npm", "install", "--package-lock-only", "--ignore-scripts", "--no-audit",
                    "--no-fund", f"--registry={REGISTRY}"], cwd=tmp, check=True,
                   stdout=subprocess.DEVNULL)
    lock = json.load(open(os.path.join(tmp, "package-lock.json")))

packages = lock["packages"]
for key, entry in packages.items():
    if key:
        assert entry["resolved"].startswith(REGISTRY), key
        assert entry["integrity"].startswith("sha512-"), key


def compact(lock):
    """The form the server reads: version as its dot separated parts, the address with {v}."""
    out = {}
    for key, entry in lock["packages"].items():
        if not key:
            continue
        version, url = entry["version"], entry["resolved"]
        assert url.count(version) == 1, key
        item = {"v": version.split("."), "u": url.replace(version, "{v}"), "i": entry["integrity"]}
        for field in ("os", "cpu", "libc"):
            if field in entry:
                item[field] = entry[field]
        out[key] = item
    return {"format": 1, "packages": out}


os.makedirs(OUT, exist_ok=True)
path = os.path.join(OUT, f"{HARNESS}-{VERSION}.json")
with open(path, "w") as f:
    json.dump(compact(lock), f, indent=1, sort_keys=True)
    f.write("\n")

root = packages[f"node_modules/{PACKAGE}"]
time = json.loads(subprocess.check_output(["npm", "view", PACKAGE, "time", "--json"]))
time = time[0] if isinstance(time, list) else time

def size(url):
    request = urllib.request.Request(url, headers={"Range": "bytes=0-0"})
    headers = urllib.request.urlopen(request, timeout=30).headers
    return int(headers["Content-Range"].split("/")[1]) if headers.get("Content-Range") else int(headers["Content-Length"])

sizes = {}
for platform, cpu in (("linux-x64", "x64"), ("linux-arm64", "arm64")):
    total = count = 0
    for key, entry in packages.items():
        if not key or key.endswith("-musl") or "musl" in entry.get("libc", []) and "glibc" not in entry.get("libc", []):
            continue
        if "linux" not in entry.get("os", ["linux"]) or cpu not in entry.get("cpu", [cpu]):
            continue
        total += size(entry["resolved"]); count += 1
    sizes[platform] = {"bytes": total, "packages": count}
print(json.dumps({"version": VERSION, "published_at": time[VERSION], "integrity": root["integrity"],
                  "tarball": root["resolved"], "lock": f"locks/{HARNESS}-{VERSION}.json", "sizes": sizes}, indent=2))
