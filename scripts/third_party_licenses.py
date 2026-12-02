"""Prints THIRD_PARTY_LICENSES.md: every crate compiled into zurfer.exe.

    python -I scripts/third_party_licenses.py > THIRD_PARTY_LICENSES.md

Walks `cargo metadata` from the zurfer package along normal (not build or
dev) dependencies, for the Windows x64 target.
"""

import json
import subprocess

meta = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1",
         "--filter-platform", "x86_64-pc-windows-msvc"]
    )
)
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
root = next(p["id"] for p in meta["packages"] if p["name"] == "zurfer")

seen, stack = set(), [root]
while stack:
    pid = stack.pop()
    if pid in seen:
        continue
    seen.add(pid)
    for dep in nodes[pid]["deps"]:
        if any(k["kind"] is None for k in dep["dep_kinds"]):
            stack.append(dep["pkg"])
seen.discard(root)

print("# Third-party licences\n")
print("Rust crates compiled into `zurfer.exe`. Each is used under the licence")
print("shown; full texts are in each crate's repository. Bundled filter lists")
print("and their licences are listed in `FILTER_LISTS.md`.\n")
print("| Crate | Version | Licence | Source |")
print("|---|---|---|---|")
for p in sorted((packages[i] for i in seen), key=lambda p: p["name"]):
    print(f"| {p['name']} | {p['version']} | {p.get('license') or 'see source'} "
          f"| {p.get('repository') or ''} |")
