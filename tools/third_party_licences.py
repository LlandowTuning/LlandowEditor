#!/usr/bin/env python3
"""List the licences of everything the editor and analyser (default
features) is built from, and check them against the policy in `deny.toml`.

  python tools/third_party_licences.py            write THIRD-PARTY-NOTICES.md
  python tools/third_party_licences.py --check    fail if the file is out of date or
                                                  a package has a licence outside the
                                                  allow-list (also prints the findings)
  python tools/third_party_licences.py --full OUT.md
                                                  also write every package's licence
                                                  files (from the local cargo sources)
                                                  to OUT.md, for packaging

The inventory comes from `cargo metadata --locked --format-version 1` (licence and
repository of each package) and `cargo tree` (which packages): the
dependency closure of both binaries over normal and build edges (dev-dependencies are
not shipped), for every platform. Packages reached only through build edges are
listed apart: they run at build time and are not linked into the program.
Standard library only.
"""
import json
import os
import re
import subprocess
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
OUT = os.path.join(ROOT, "THIRD-PARTY-NOTICES.md")
ROOT_PACKAGES = ["-p", "le-app", "-p", "le-analyser"]

# Keep in step with `[licenses] allow` in deny.toml.
ALLOW = {
    "MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "Unicode-3.0",
    "Unicode-DFS-2016", "MPL-2.0", "CC0-1.0", "BSL-1.0", "OFL-1.1", "0BSD", "Unlicense",
}
# `X WITH Y` is accepted when X is allowed and Y is one of these.
ALLOW_EXCEPTIONS = {"LLVM-exception"}
# Licences accepted for one package only, with the reason (keep in step with
# `[[licenses.exceptions]]` in deny.toml). epaint_default_fonts bundles egui's
# default fonts, among them Ubuntu-Light under the Ubuntu Font Licence 1.0 (a
# free font licence; it is not on the general allow-list because it is not an
# OSI/FSF-listed software licence and is used for font data only).
# webpki-roots is the list of web certificate authorities HTTPS is verified
# against: data, under the permissive data licence CDLA-Permissive-2.0.
EXCEPTIONS = {"epaint_default_fonts": {"Ubuntu-font-1.0"}, "webpki-roots": {"CDLA-Permissive-2.0"}}
# Words that always get a person's attention, even inside an allowed expression.
UNUSUAL = re.compile(r"GPL|SSPL|CC-BY-NC|CC-BY-ND|proprietary|Commons-Clause|BUSL|Elastic", re.I)

HEADER = """\
# Third-party notices

LlandowEditor and Llandow Analyser (default features) are built from the
packages below. Each keeps its own licence. LlandowEditor's own licence is in
[LICENSING.md](LICENSING.md).

This file is generated; do not edit it. To regenerate it after a dependency
change, run from the repository root:

    python tools/third_party_licences.py

`python tools/third_party_licences.py --check` (run in CI) fails when the file is
out of date. The licence policy is `deny.toml`. The full licence texts of every
package come with `python tools/third_party_licences.py --full OUT.md`.

"""


def metadata():
    out = subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1"],
        cwd=ROOT, check=True, capture_output=True,
    ).stdout
    return json.loads(out)


def tree_names(edges):
    """(name, version) of every package `cargo tree` finds for both applications, over the
    given dependency kinds, on every platform. (cargo metadata unifies features across
    the whole workspace, so with the closed extensions present it lists packages
    neither application uses.)"""
    out = subprocess.run(
        ["cargo", "tree", "--locked", *ROOT_PACKAGES, "-e", edges, "--target", "all", "--prefix", "none", "-f", "{p}"],
        cwd=ROOT, check=True, capture_output=True,
    ).stdout.decode("utf-8")
    return {m.groups() for m in re.finditer(r"^(\S+) v(\S+)", out, re.M)}


def closure(meta):
    by_key = {(p["name"], p["version"]): p for p in meta["packages"] if p["source"] is not None}
    shipped = tree_names("normal")
    everything = tree_names("normal,build")
    keep = lambda keys: sorted((by_key[k] for k in keys if k in by_key), key=lambda p: (p["name"], p["version"]))
    return keep(shipped), keep(everything - shipped)


def tokens(expr):
    return re.findall(r"\(|\)|[A-Za-z0-9.+\-]+", expr)


def evaluate(expr, extra=frozenset()):
    """(ok, problems) for an SPDX expression against the allow-list."""
    allow = ALLOW | set(extra)
    toks = tokens(expr.replace("/", " OR "))
    pos = 0
    problems = []

    def peek():
        return toks[pos] if pos < len(toks) else None

    def take():
        nonlocal pos
        pos += 1
        return toks[pos - 1]

    def atom():
        t = take()
        if t == "(":
            v = parse_or()
            if peek() == ")":
                take()
            return v
        ok = t in allow or t.rstrip("+") in allow
        if peek() == "WITH":
            take()
            ex = take()
            ok = ok and ex in ALLOW_EXCEPTIONS
            if not ok:
                problems.append(f"{t} WITH {ex}")
        elif not ok:
            problems.append(t)
        return ok

    def parse_and():
        v = atom()
        while peek() == "AND":
            take()
            v = atom() and v
        return v

    def parse_or():
        v = parse_and()
        while peek() == "OR":
            take()
            v = parse_and() or v
        return v

    ok = parse_or() if toks else False
    return ok, ([] if ok else problems)


def findings(packages):
    """(problems, notes): problems fail --check; notes are only listed."""
    problems, notes = [], []
    for p in packages:
        expr = p.get("license")
        who = f"{p['name']} {p['version']}"
        if not expr:
            problems.append(f"{who}: no licence field" + (f" (licence file {p['license_file']})" if p.get("license_file") else ""))
            continue
        ok, bad = evaluate(expr, EXCEPTIONS.get(p["name"], ()))
        if p["name"] in EXCEPTIONS and ok and not evaluate(expr)[0]:
            notes.append(f"{who}: '{expr}' accepted by exception ({', '.join(sorted(EXCEPTIONS[p['name']]))}); see deny.toml")
        if not ok:
            problems.append(f"{who}: '{expr}' is not in the allow-list ({', '.join(bad) or 'unparsed'})")
        elif UNUSUAL.search(expr):
            notes.append(f"{who}: '{expr}' offers a copyleft alternative; the permissive one is used")
        if "/" in expr:
            notes.append(f"{who}: '{expr}' is not an SPDX expression (a slash stands for OR)")
    return problems, notes


def row(p):
    repo = p.get("repository") or p.get("homepage") or ""
    lic = (p.get("license") or "(none)").replace("|", "\\|")
    return f"| {p['name']} | {p['version']} | {lic} | {repo} |"


def render(shipped, built, probs, notes):
    lines = [HEADER.rstrip("\n"), ""]
    if probs or notes:
        lines += ["## Findings and notes", ""]
        lines += [f"- **Not in the allow-list:** {x}" for x in probs]
        lines += [f"- {x}" for x in notes]
        lines += [""]
    lines += [f"## Linked into the program ({len(shipped)} packages)", "", "| Package | Version | Licence | Repository |", "|---|---|---|---|"]
    lines += [row(p) for p in shipped]
    lines += ["", f"## Used only to build it ({len(built)} packages)", "", "| Package | Version | Licence | Repository |", "|---|---|---|---|"]
    lines += [row(p) for p in built]
    lines += [""]
    return "\n".join(lines)


def licence_files(p):
    d = os.path.dirname(p["manifest_path"])
    if p["name"] == "ltn-protocol":
        d = os.path.dirname(d)  # The MIT notice is at the root of the pinned repository.
    names = sorted(
        n for n in os.listdir(d)
        if re.match(r"(?i)^(licen[cs]e|copying|notice|unlicense)", n) and os.path.isfile(os.path.join(d, n))
    )
    return [(n, open(os.path.join(d, n), "rb").read().decode("utf-8", "replace")) for n in names]


def write_full(path, shipped, built):
    parts = ["# Third-party licence texts\n\nGenerated by tools/third_party_licences.py --full.\n"]
    for p in shipped + built:
        parts.append(f"\n---\n\n## {p['name']} {p['version']} ({p.get('license') or 'no licence field'})\n")
        files = licence_files(p)
        if not files:
            parts.append("\n(no licence file in the package; see its repository)\n")
        for n, text in files:
            parts.append(f"\n### {n}\n\n```\n{text.strip()}\n```\n")
    with open(path, "wb") as f:
        f.write("".join(parts).encode("utf-8"))


def main(argv):
    check = "--check" in argv
    full = argv[argv.index("--full") + 1] if "--full" in argv else None
    meta = metadata()
    shipped, built = closure(meta)
    probs, notes = findings(shipped + built)
    text = render(shipped, built, probs, notes).encode("utf-8")
    for line in probs:
        print("FINDING:", line)
    for line in notes:
        print("note:", line)
    if full:
        write_full(full, shipped, built)
        print(f"wrote {full}")
    if check:
        have = open(OUT, "rb").read() if os.path.exists(OUT) else b""
        if have != text:
            print("FAIL: THIRD-PARTY-NOTICES.md is out of date; run: python tools/third_party_licences.py")
            return 1
        if probs:
            print("FAIL: licences outside the allow-list (see FINDING lines)")
            return 1
        print(f"ok: THIRD-PARTY-NOTICES.md is up to date ({len(shipped)} linked, {len(built)} build-only packages, no findings, {len(notes)} notes)")
        return 0
    with open(OUT, "wb") as f:
        f.write(text)
    print(f"wrote {OUT}: {len(shipped)} linked, {len(built)} build-only packages, {len(probs)} findings, {len(notes)} notes")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
