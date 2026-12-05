#!/usr/bin/env python3
"""Writes the license texts of all dependencies to target/THIRD_PARTY_LICENSES.txt."""
import json
import pathlib
import subprocess

root = pathlib.Path(__file__).resolve().parent.parent
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--locked"], cwd=root))
out = ["Third-party software used by Analixy Crawler\n"]
for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    if p["name"] == "analixy-crawler":
        continue
    out.append(f"\n{'=' * 72}\n{p['name']} {p['version']} — {p['license']}\n{p.get('repository') or ''}\n")
    base = pathlib.Path(p["manifest_path"]).parent
    for f in sorted(base.rglob("*")):
        if f.is_file() and f.name.upper().startswith(
                ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "OFL", "UFL")):
            out.append(f"\n--- {f.relative_to(base)} ---\n{f.read_text(errors='replace')}")
target = root / "target"
target.mkdir(exist_ok=True)
(target / "THIRD_PARTY_LICENSES.txt").write_text("".join(out), encoding="utf-8")
