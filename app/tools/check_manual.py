#!/usr/bin/env python3
"""Check that the user manual (app/ui/manual.md) keeps up with the app (run in CI).

Fails when:
* the manual's version line does not match the app version in
  app/src-tauri/tauri.conf.json, so every release bump makes someone
  read the manual again;
* a section in the app's section list (index.html) has no `## ` heading
  of the same name in the manual;
* a word in bold, which the manual uses for words on the screen, no longer
  appears anywhere in the app's UI files (a renamed or removed button);
* the manual uses Markdown the in-app viewer does not render (HTML, images).

Bold text that is a label in the manual rather than a word on the screen
goes in NOT_ON_SCREEN below.
"""
import json, pathlib, re, sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
UI = ROOT / "app" / "ui"
MANUAL = UI / "manual.md"

# Bold words in the manual that are labels or emphasis of a value, not UI text.
NOT_ON_SCREEN = {
    # macOS's own words, in the manual's Mac install steps
    "Applications",
    "System Settings",
    "Privacy & Security",
    "Open Anyway",
}

errors = []
text = MANUAL.read_text(encoding="utf-8")
lines = text.split("\n")

version = json.loads((ROOT / "app" / "src-tauri" / "tauri.conf.json").read_text())["version"]
if lines[0].strip() != "# Aether DV manual":
    errors.append('the first line must be "# Aether DV manual"')
m = re.search(r"^This manual describes Aether DV (\d+\.\d+\.\d+)\.$", text, re.M)
if not m:
    errors.append('missing the line "This manual describes Aether DV X.Y.Z."')
elif m.group(1) != version:
    errors.append(f"the manual describes {m.group(1)} but the app is {version}: "
                  "review the manual for this release, then update its version line")

headings = {l[3:].strip() for l in lines if l.startswith("## ")}
index = (UI / "index.html").read_text(encoding="utf-8")
for view, label in re.findall(r'data-view="([a-z]+)"[^>]*>(?:<span[^>]*>[^<]*</span>)?([^<]+)<', index):
    if view == "manual":
        continue
    if label.strip() not in headings:
        errors.append(f'the section list has "{label.strip()}" but the manual has no "## {label.strip()}"')

corpus = "\n".join(p.read_text(encoding="utf-8") for p in (UI / "app.js", UI / "profiles.js", UI / "index.html", UI / "radio-guides.json"))
in_code = False
for n, l in enumerate(lines, 1):
    if l.startswith("```"):
        in_code = not in_code
        continue
    if in_code:
        continue
    if re.search(r"<[A-Za-z/!]", re.sub(r"`[^`]*`", "", l)):
        errors.append(f"line {n}: HTML is not shown by the in-app viewer")
    if "![" in l:
        errors.append(f"line {n}: images are not shown by the in-app viewer")
    for b in re.findall(r"\*\*(.+?)\*\*", re.sub(r"`[^`]*`", lambda x: x.group(0).replace("*", ""), l)):
        word = b.replace("`", "").strip().rstrip(".:,;")
        if not word or word in NOT_ON_SCREEN:
            continue
        variants = {word, word.replace("...", "…"), word.replace("…", "...")}
        if not any(v in corpus for v in variants):
            errors.append(f'line {n}: "{word}" is in bold (a word on the screen) but is not in the app\'s UI files; '
                          "fix the manual, or add it to NOT_ON_SCREEN in this script if it is a label")

if errors:
    print("manual.md:", *errors, sep="\n  ")
    sys.exit(1)
print(f"manual.md: describes {version}, {len(headings)} sections, every section-list entry covered")
