"""Prints the licence texts of every crate that ends up in the program."""
import json, pathlib, subprocess, sys

sys.stdout.reconfigure(encoding="utf-8")
TARGET = "x86_64-pc-windows-msvc"
run = lambda *a: subprocess.run(["cargo", *a, "--locked"], check=True, capture_output=True, encoding="utf-8").stdout
used = {tuple(l.split()[:2]) for l in run("tree", "--target", TARGET, "-e", "normal", "--prefix", "none").splitlines() if l.strip()}
texts = {}
for p in json.loads(run("metadata", "--format-version", "1", "--filter-platform", TARGET))["packages"]:
    if (p["name"], "v" + p["version"]) not in used or p["name"] == "mangrove":
        continue
    name = f'{p["name"]} {p["version"]} ({p["license"] or "see its licence file"})'
    files = [f for f in sorted(pathlib.Path(p["manifest_path"]).parent.iterdir()) if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"))]
    for f in files or [None]:
        texts.setdefault(f.read_text(encoding="utf-8", errors="replace").strip() if f else "No licence file in the package.", []).append(name)
print("Mangrove contains these open-source packages.\n")
for text, names in texts.items():
    print("=" * 78, *sorted(set(names)), "-" * 78, text, "", sep="\n")
