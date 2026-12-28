"""Collect attribution files from Cargo's target-specific dependency graph."""

import json
import sys
from pathlib import Path

LICENSE_NAMES = ("LICENSE", "LICENCE", "COPYING")
NOTICE_NAMES = ("NOTICE", "COPYRIGHT")

# Cargo emits UTF-8. Match Unix notices even on Windows with a legacy code page.
sys.stdout.reconfigure(encoding="utf-8", newline="\n")
metadata = json.load(sys.stdin.buffer)
packages = sorted(metadata["packages"], key=lambda p: (p["name"], p["version"]))
documents = {}

for package in packages:
    if package["id"] in metadata["workspace_members"]:
        print(f'{package["name"]} {package["version"]} ({package["license"]})')
        continue

    name = f'{package["name"]}-{package["version"]}'
    root = Path(package["manifest_path"]).parent
    # Some crates omit license files that live at the upstream workspace root.
    supplement = Path("licenses") / name
    if supplement.is_dir() and not (supplement / "NOTICE").is_file():
        sys.exit(f"Missing upstream NOTICE for {name}")
    found_license = False
    for directory in (root, supplement):
        for path in sorted(directory.rglob("*")):
            filename = path.name.upper()
            if not filename.startswith(LICENSE_NAMES + NOTICE_NAMES):
                continue
            if not path.is_file() or path.is_symlink():
                continue
            text = path.read_text(encoding="utf-8").strip()
            if text:
                found_license |= filename.startswith(LICENSE_NAMES)
                label = f'{name} ({package["license"]}) / {path.relative_to(directory).as_posix()}'
                documents.setdefault(text, []).append(label)
    if not found_license:
        sys.exit(f"Missing license text for {name}")

print("\nThird-party notices for the Cargo dependency graph, including build and test dependencies.")
for text, labels in documents.items():
    print("\n" + "=" * 72)
    print(*labels, sep="\n")
    print("\n" + text)
