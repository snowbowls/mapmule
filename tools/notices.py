#!/usr/bin/env python3
"""Writes the licences of every library inside the Windows app to a file.
Usage: tools/notices.py <output file>"""
import json, pathlib, subprocess, sys
from collections import defaultdict

# Texts for libraries that come without one, by the start of the library's name.
EXTRA = pathlib.Path(__file__).resolve().parent / "licences"
ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGET = "x86_64-pc-windows-gnu"
run = lambda *a: subprocess.run(a, cwd=ROOT, check=True, capture_output=True, text=True).stdout
meta = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", TARGET))
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
ours = set(meta["workspace_members"])

# Only what ends up in the app: no build tools and no test helpers.
todo, used = [i for i in ours if packages[i]["name"] == "mapmule"], set()
while todo:
    at = todo.pop()
    if at in used:
        continue
    used.add(at)
    todo += [d["pkg"] for d in nodes[at]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]

texts, missing, kinds = defaultdict(list), [], defaultdict(int)
for p in sorted((packages[i] for i in used - ours), key=lambda p: (p["name"], p["version"])):
    folder = pathlib.Path(p["manifest_path"]).parent
    name = f'{p["name"]} {p["version"]} ({p["license"] or "see its text"})'
    kinds[p["license"]] += 1
    found = sorted(f for f in folder.iterdir() if f.is_file() and f.name.lower().startswith(("license", "licence", "copying", "notice", "unlicense", "copyright")))
    if not found:
        found = [f for f in EXTRA.glob("*.txt") if p["name"].startswith(f.stem) or (p["name"], f.stem) == ("pageant", "russh")]
    if not found:
        missing.append(f'{name}  {p["repository"] or ""}'.strip())
    for f in found:
        texts[f.read_text(errors="replace").strip()].append(name)

texts[(EXTRA / "WebView2Loader.txt").read_text().strip()].append("WebView2Loader.dll (BSD-3-Clause)")

out = ["Mapmule contains these libraries. Thank you to everyone who wrote them.",
       "The source code of each one is at https://crates.io/crates/NAME/VERSION, unchanged.", ""]
for text, names in sorted(texts.items(), key=lambda t: -len(t[1])):
    out += ["=" * 78, *dict.fromkeys(names), "-" * 78, text, ""]
if missing:
    out += ["=" * 78, "These name their licence, but come without a copy of its text:", *missing, ""]
pathlib.Path(sys.argv[1]).write_text("\n".join(out))
for kind, n in sorted(kinds.items(), key=lambda k: -k[1]):
    print(f"{n:4} {kind}")
if missing:
    sys.exit("\n  ".join(["No licence text for these. Add one to tools/licences:", *missing]))
