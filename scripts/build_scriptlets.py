"""Extracts uBlock Origin's scriptlets into adblock-rust resources.

    python -I scripts/build_scriptlets.py <uBlock-source-dir> <out.json>

Reads uBO's src/js/resources/*.js as TEXT and never executes it. uBO
declares each scriptlet as a top-level `[export] function name(...) { ... }`
(or `class`), closed by a `}` in column 0, and registers it with either
`registerScriptlet(fn, { name, aliases, dependencies, requiresTrust })` or
`builtinScriptlets.push({ name, fn, dependencies, ... })`.

adblock-rust injects function-style resources by emitting the function source
plus its dependencies, then calling it with the filter's arguments. Top-level
scriptlets become "application/javascript"; helpers (".fn" names) become
"fn/javascript", usable only as dependencies. Scriptlets uBO limits to trusted
lists get permission bit 1, which Zurfer grants only to uBO's own lists.
"""

import base64
import json
import pathlib
import re
import sys

src_dir, out = pathlib.Path(sys.argv[1]) / "src/js/resources", sys.argv[2]
FUNC = re.compile(r"^(?:export )?((?:async )?(?:function|class) (\w+)\b.*?^\}$)", re.M | re.S)
REG = re.compile(r"^registerScriptlet\(\s*(\w+)\s*,\s*\{(.*?)^\}\);", re.M | re.S)
PUSH = re.compile(r"^builtinScriptlets\.push\(\{(.*?)^\}\);", re.M | re.S)


def strings(block, key):
    m = re.search(key + r":\s*\[(.*?)\]", block, re.S)
    return re.findall(r"[\w'.-]+", m.group(1)) if m else []


def name_of(block):
    return re.search(r"\bname:\s*'([^']+)'", block).group(1)


functions, entries = {}, []
# Helpers such as urlSkip live one level up (src/js); resources/ wins on clashes.
for path in sorted(src_dir.parent.glob("*.js")):
    text = path.read_text(encoding="utf-8")
    functions.update({m.group(2): m.group(1) for m in FUNC.finditer(text)})
for path in sorted(src_dir.glob("*.js")):
    text = path.read_text(encoding="utf-8")
    functions.update({m.group(2): m.group(1) for m in FUNC.finditer(text)})
    entries += [(m.group(1), m.group(2)) for m in REG.finditer(text)]
    for m in PUSH.finditer(text):
        fn = re.search(r"\bfn:\s*(\w+)", m.group(1))
        entries.append((fn.group(1) if fn else None, m.group(1)))

fn_to_name = {fn: name_of(block) for fn, block in entries}
resources = []
for fn, block in entries:
    name = name_of(block)
    if fn not in functions:
        sys.exit(f"function {fn!r} for {name} not found")
    deps = [
        d.strip("'") if d.startswith("'") else fn_to_name[d]
        for d in strings(block, "dependencies")
    ]
    r = {
        "name": name,
        "aliases": [a.strip("'") for a in strings(block, "aliases")],
        "kind": {"mime": "fn/javascript" if name.endswith(".fn") else "application/javascript"},
        "content": base64.b64encode(functions[fn].encode()).decode(),
        "dependencies": deps,
    }
    if re.search(r"\brequiresTrust:\s*true", block):
        r["permission"] = 1
    resources.append(r)

missing = {d for r in resources for d in r["dependencies"]} - {r["name"] for r in resources}
if missing:
    sys.exit(f"unresolved dependencies: {sorted(missing)}")
pathlib.Path(out).write_text(json.dumps(resources), encoding="utf-8")
print(f"{len(resources)} scriptlets -> {out}")
