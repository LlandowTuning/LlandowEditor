#!/usr/bin/env python3
"""Build a small .ltdef file for one binary file.

This script follows spec/ltdef/LTDEF.md and nothing else: it uses no code of
the editor and only the Python standard library. It exists to prove that the
specification is enough to write a definition file another program can read.

  python make_minimal_ltdef.py INPUT.bin OUTPUT.ltdef \
      [--name NAME] [--exported-at 2026-12-12T09:00:00Z] \
      [--map NAME:ADDRESS:COLUMNSxROWS:STORAGE:FACTOR[:OFFSET[:UNIT]]] ...

The target is made from the input file: its length, its SHA-256, and a check
of its first four bytes (or fewer, for a shorter file). Every --map becomes a
map with the given layout (ADDRESS decimal or 0x hexadecimal; STORAGE one of u8,
u16HiLo, u16LoHi, u32HiLo, u32LoHi, f32HiLo, f32LoHi). Map identifiers are
made from the names. The output is the same for the same arguments.
"""
import argparse
import hashlib
import json
import re
import sys


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("input")
    ap.add_argument("output")
    ap.add_argument("--name", default="Minimal by script")
    ap.add_argument("--exported-at", default="2026-12-12T09:00:00Z")
    ap.add_argument("--map", action="append", default=[])
    a = ap.parse_args()

    image = open(a.input, "rb").read()
    maps = []
    used = set()
    for spec in a.map:
        parts = spec.split(":")
        if len(parts) < 5:
            sys.exit("--map needs NAME:ADDRESS:COLUMNSxROWS:STORAGE:FACTOR")
        name, address, size, storage, factor = parts[:5]
        columns, rows = (int(n) for n in size.lower().split("x"))
        base = re.sub(r"[^A-Za-z0-9_-]+", "-", name).strip("-")[:60] or "map"
        map_id, n = base, 1
        while map_id in used:
            n += 1
            map_id = f"{base}-{n}"
        used.add(map_id)
        m = {
            "mapId": map_id, "name": name, "address": int(address, 0),
            "columns": columns, "rows": rows, "storage": storage, "factor": float(factor) if "." in factor else int(factor),
        }
        if len(parts) > 5 and parts[5]:
            m["offset"] = float(parts[5])
        if len(parts) > 6 and parts[6]:
            m["unit"] = parts[6]
        maps.append(m)

    doc = {
        "format": "ltdef",
        "formatVersion": {"major": 1, "minor": 2},
        "exportedAt": a.exported_at,
        "definition": {"name": a.name},
        "target": {
            "length": len(image),
            "sha256": hashlib.sha256(image).hexdigest(),
            "checks": [{"address": 0, "bytes": image[:4].hex()}] if image else [],
        },
    }
    if maps:
        doc["maps"] = maps
    with open(a.output, "wb") as f:
        f.write((json.dumps(doc, indent=2) + "\n").encode("utf-8"))


if __name__ == "__main__":
    main()
