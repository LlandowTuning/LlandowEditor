#!/usr/bin/env python3
"""Check that the public tree stands on its own.

  1. Every relative link in a Markdown file points at a file or folder that
     exists (so nothing links to internal/ or extensions/, which are not in the
     public repository).
  2. No public text file names a path under internal/ or extensions/, except the
     few files that describe the split itself (ALLOWED_NAMING below), and none
     cites a working paper that lives in internal/ (INTERNAL_NAMES).

Usage: python .github/scripts/check_links.py   (from anywhere)
Standard library only.
"""
import os
import re
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
SKIP_DIRS = {"target", ".git", "extensions", "internal", "node_modules"}
# Files that may name internal/ or extensions/ because they are about the split
# or are the licence files that say what extensions/ is.
ALLOWED_NAMING = {
    "Cargo.toml",
    "LICENSING.md",
    "README.md",
    "CONTRIBUTING.md",
    "docs/BUILDING.md",
    "tools/source-files.txt",  # Includes the nested public services module.
    ".github/scripts/check-extension-boundary.sh",
    ".github/scripts/check-private-boundary.sh",
    ".github/scripts/check_links.py",
    ".github/workflows/ci.yml",
    ".gitignore",
}
NAMING = re.compile(rb"(?<![A-Za-z0-9_-])(?<!\{\}/)(?<!/updates/)(internal|extensions)/[A-Za-z0-9_.-]")
# Documents that live in internal/ (or are gone): a public file must not cite them.
INTERNAL_NAMES = re.compile(
    rb"HANDOVER-GATEWAY|WEB-SERVICES|WEB[0-9]+-GATEWAY|PHASE1-PLAN|COMPARE-PLAN|COMMAND-ENGINE|LAUNCH-CHECK"
    rb"|[A-Z0-9]+MAPS-PLAN|WINOLS-FEATURE-INVENTORY|WINOLS-HEX-EDITOR|SPIKE-HEX-GRID|Start-DevDesktop"
    rb"|gateway_smoke|SPEC2\.md|(?<![A-Z0-9])SPEC\.md|docs/status/|docs/website/|docs/archive/"
)
LINK = re.compile(r"\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")


def files():
    for dp, dns, fns in os.walk(ROOT):
        rel = os.path.relpath(dp, ROOT).replace("\\", "/")
        dns[:] = [d for d in dns if not (d in SKIP_DIRS and (rel == "." or d in ("target", ".git")))]
        for f in fns:
            yield os.path.join(dp, f), (f if rel == "." else rel + "/" + f)


failed = 0
for path, rel in files():
    data = open(path, "rb").read()
    if b"\0" in data[:4096]:
        continue
    if rel not in ALLOWED_NAMING and NAMING.search(data):
        for m in NAMING.finditer(data):
            line = data.count(b"\n", 0, m.start()) + 1
            print(f"FAIL: {rel}:{line} names a path under {m.group(1).decode()}/")
            failed = 1
    if rel not in ALLOWED_NAMING:
        for m in INTERNAL_NAMES.finditer(data):
            line = data.count(b"\n", 0, m.start()) + 1
            print(f"FAIL: {rel}:{line} cites {m.group(0).decode()}, which is not in the public repository")
            failed = 1
    if rel.endswith(".md"):
        text = data.decode("utf-8", "replace")
        in_fence = False
        for n, line in enumerate(text.splitlines(), 1):
            if line.lstrip().startswith("```"):
                in_fence = not in_fence
            if in_fence:
                continue
            for m in LINK.finditer(line):
                target = m.group(1).split("#")[0]
                if not target or re.match(r"^[a-zA-Z][a-zA-Z0-9+.-]*:", target) or target.startswith("<"):
                    continue
                full = os.path.normpath(os.path.join(os.path.dirname(path), target))
                if not os.path.exists(full):
                    print(f"FAIL: {rel}:{n} links to {target}, which does not exist")
                    failed = 1
if failed:
    sys.exit(1)
print("ok: no dangling links, nothing public names internal/ or extensions/")
