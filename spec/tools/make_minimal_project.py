#!/usr/bin/env python3
"""Build a minimal LlandowEditor project (.ltproj) from one binary file.

This script follows spec/ltproj/LTPROJ.md and nothing else: it uses no code of
the editor and only the Python standard library. It exists to prove that the
specification is enough to write a project another program can open, and as a
recipe for people who write such programs.

  python make_minimal_project.py INPUT.bin OUTPUT.ltproj \
      [--project-id ID] [--name NAME] [--created-at 2026-12-12T09:00:00Z] \
      [--edit OFFSET:HEX] [--unsaved OFFSET:HEX]

The project has one element (the input file) and one version, Original. With
--edit it has a second version, Edited, which is the first with the given
bytes replaced and is stored as a delta .ltv file. With --unsaved the project
also has a journal holding one change on top of the newest version: an edit
that was made and not yet saved as a version. OFFSET is a number (decimal, or
hexadecimal with 0x); HEX is the new bytes as hexadecimal digits.

The output is the same for the same arguments: nothing in it depends on the
time or on a random number.
"""
import argparse
import hashlib
import json
import os
import struct
import sys

SCHEMA_VERSION = 1            # LTPROJ.md, "Project format number"
VERSIONS_SCHEMA_VERSION = 2   # LTPROJ.md section 8
MAGIC = b"LTVBLOB1"           # LTPROJ.md, "Version files"


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def write_json(path, value):
    """JSON, UTF-8, no byte order mark, LF line ends, one final LF."""
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write((json.dumps(value, indent=2, ensure_ascii=False) + "\n").encode("utf-8"))


def write_bytes(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data)


def parse_edit(text, length):
    offset, _, digits = text.partition(":")
    offset = int(offset, 0)
    new = bytes.fromhex(digits)
    if not new or offset < 0 or offset + len(new) > length:
        sys.exit("--edit / --unsaved: the bytes must be at least one byte and lie inside the file")
    return offset, new


def delta_ltv(writer, version_id, element_id, base_id, base, new):
    """A delta .ltv file (LTPROJ.md, "Version files"): the records of the
    changed runs, changes closer together than 7 unchanged bytes merged."""
    runs = []
    i = 0
    while i < len(new):
        if new[i] == base[i]:
            i += 1
            continue
        start = i
        end = i + 1
        j = i + 1
        while j < len(new) and j - end <= 6:       # at most 6 unchanged bytes between
            if new[j] != base[j]:
                end = j + 1
            j += 1
        runs.append((start, end))
        i = end
    body = b"".join(struct.pack("<QI", s, e - s) + base[s:e] + new[s:e] for s, e in runs)
    header = {
        "schemaVersion": SCHEMA_VERSION,
        "writtenBy": writer,
        "versionId": version_id,
        "elementId": element_id,
        "kind": "delta",
        "baseVersionId": base_id,
        "length": len(new),
        "sha256": sha256(new),
        "ranges": len(runs),
    }
    head = json.dumps(header, separators=(",", ":")).encode("utf-8")
    return MAGIC + struct.pack("<I", len(head)) + head + body


def journal_line(obj):
    """One journal line: the JSON text, a space, the first 16 lowercase hex
    digits of the SHA-256 of that JSON text, LF (LTPROJ.md, "The journal")."""
    text = json.dumps(obj, separators=(",", ":")).encode("utf-8")
    return text + b" " + sha256(text)[:16].encode("ascii") + b"\n"


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("input")
    ap.add_argument("output")
    ap.add_argument("--project-id", default="minimal-by-script")
    ap.add_argument("--name", default="Minimal by script")
    ap.add_argument("--created-at", default="2026-12-12T09:00:00Z")
    ap.add_argument("--edit")
    ap.add_argument("--unsaved")
    ap.add_argument("--app", default="make_minimal_project.py")
    ap.add_argument("--app-version", default="1")
    a = ap.parse_args()

    image = open(a.input, "rb").read()
    if not 1 <= len(image) <= 64 << 20:
        sys.exit("the file must be 1 byte to 64 MiB")
    if os.path.exists(a.output) and os.listdir(a.output):
        sys.exit("the output folder must be empty or absent")
    writer = {"app": a.app, "version": a.app_version}
    element_id = "main"
    version_id = "original"
    out = a.output

    versions = [{
        "versionId": version_id, "parentId": None, "name": "Original", "notes": "", "state": "",
        "createdAt": a.created_at,
        "elements": {element_id: {"length": len(image), "sha256": sha256(image)}},
    }]
    newest_id, newest = version_id, image

    # The first import: the element's bytes, exactly as they were.
    write_bytes(f"{out}/elements/{element_id}.bin", image)

    if a.edit:
        offset, new = parse_edit(a.edit, len(image))
        edited = image[:offset] + new + image[offset + len(new):]
        versions.append({
            "versionId": "edited", "parentId": version_id, "name": "Edited", "notes": "", "state": "",
            "createdAt": a.created_at,
            "elements": {element_id: {"length": len(edited), "sha256": sha256(edited)}},
        })
        write_bytes(f"{out}/versions/edited/{element_id}.ltv", delta_ltv(writer, "edited", element_id, version_id, image, edited))
        newest_id, newest = "edited", edited

    if a.unsaved:
        offset, new = parse_edit(a.unsaved, len(image))
        before = newest[offset:offset + len(new)]
        journal = journal_line({"schemaVersion": SCHEMA_VERSION, "baseVersionId": newest_id})
        journal += journal_line({"seq": 1, "elementId": element_id, "offset": offset, "before": before.hex(), "after": new.hex()})
        write_bytes(f"{out}/working/journal", journal)

    write_json(f"{out}/versions/versions.json", {
        "schemaVersion": VERSIONS_SCHEMA_VERSION,
        "originalVersionId": version_id,
        "originalHistory": [],
        "workingBaseVersionId": newest_id,
        "versions": versions,
    })
    write_json(f"{out}/packs/packs.json", {"schemaVersion": SCHEMA_VERSION, "packs": []})
    write_json(f"{out}/comments.json", {"schemaVersion": SCHEMA_VERSION, "comments": []})
    # project.json is written last: its presence means the project is complete.
    write_json(f"{out}/project.json", {
        "schemaVersion": SCHEMA_VERSION,
        "projectId": a.project_id,
        "name": a.name,
        "createdAt": a.created_at,
        "createdBy": writer,
        "writtenBy": writer,
        "elements": [{
            "elementId": element_id, "name": os.path.basename(a.input), "length": len(image), "sha256": sha256(image),
            "regions": [{"regionId": "all", "kind": "Flash", "start": 0, "length": len(image), "backing": {"type": "image", "offset": 0}}],
        }],
        "properties": {},
        "settings": {},
    })


if __name__ == "__main__":
    main()
