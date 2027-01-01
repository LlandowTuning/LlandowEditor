#!/usr/bin/env python3
"""Check the examples of the specifications against the JSON Schemas.

Needs Python 3 and the `jsonschema` package (4.18 or later, with `referencing`).
Uses no network: every schema is found in this folder by its "$id".

  python spec/tools/validate.py [--quiet]

What it checks:
  * every valid .ltdef example passes spec/ltdef/schema/ltdef-1.schema.json;
  * every invalid .ltdef example in spec/ltdef/examples/invalid/ is listed in
    manifest.json and README.md, and fails the schema exactly where the manifest
    says "fails" (and passes where it says "passes");
  * every JSON file of every .ltproj example and of the test fixture projects
    is of a kind it knows (a file the user attached aside) and passes the schema
    of that kind; every .ltv header and every journal line is
    checked too, including the journal's check values;
  * the example .ltpack manifest passes its schema and lists the files of the
    example project with the SHA-256 each one has.

Exit status 0 when everything matches, 1 otherwise.
"""
import hashlib
import json
import re
import struct
import sys
from pathlib import Path

try:
    from jsonschema import Draft202012Validator
    from referencing import Registry, Resource
except ImportError:  # pragma: no cover
    sys.exit("This script needs the Python package jsonschema 4.18 or later (pip install jsonschema).")

SPEC = Path(__file__).resolve().parent.parent
ROOT = SPEC.parent
FIXTURES = ROOT / "crates" / "le-core" / "tests" / "fixtures"

QUIET = "--quiet" in sys.argv
failures = []
checked = {"schemas": 0, "ltdef valid": 0, "ltdef invalid": 0, "project files": 0, "ltv": 0, "journal lines": 0,
           "pack manifests": 0}


def fail(msg):
    failures.append(msg)
    print("FAIL:", msg)


def load_schemas():
    registry = Registry()
    by_id = {}
    for path in sorted(SPEC.rglob("*.schema.json")):
        schema = json.loads(path.read_text(encoding="utf-8"))
        Draft202012Validator.check_schema(schema)
        by_id[schema["$id"]] = schema
        registry = registry.with_resource(schema["$id"], Resource.from_contents(schema))
        checked["schemas"] += 1
    return registry, by_id


REGISTRY, SCHEMAS = load_schemas()


def validator(schema_id):
    return Draft202012Validator(SCHEMAS[schema_id], registry=REGISTRY)


def errors_of(schema_id, instance):
    return sorted(validator(schema_id).iter_errors(instance), key=lambda e: list(e.absolute_path))


def check_instance(schema_id, instance, where):
    errs = errors_of(schema_id, instance)
    for e in errs[:5]:
        fail(f"{where}: {'/'.join(map(str, e.absolute_path)) or '(top)'}: {e.message[:200]}")
    return not errs


# ---------------------------------------------------------------- .ltdef ----
LTDEF = "urn:llandoweditor:spec:ltdef:1"


def load_json(path):
    return json.loads(path.read_bytes().decode("utf-8-sig"))


def ltdef_examples():
    folder = SPEC / "ltdef" / "examples"
    for path in sorted(folder.glob("*.ltdef")):
        if check_instance(LTDEF, load_json(path), path.relative_to(ROOT).as_posix()):
            checked["ltdef valid"] += 1

    inv = folder / "invalid"
    manifest = json.loads((inv / "manifest.json").read_text(encoding="utf-8"))
    readme = (inv / "README.md").read_text(encoding="utf-8")
    listed = {m["file"] for m in manifest}
    present = {p.name for p in inv.glob("*.ltdef")}
    for name in sorted(present - listed):
        fail(f"{name} is in invalid/ but not in manifest.json")
    for name in sorted(listed - present):
        fail(f"{name} is in manifest.json but not in invalid/")
    for m in manifest:
        if m["file"] not in readme:
            fail(f"{m['file']} is not in invalid/README.md")
        if m["outcome"] not in ("refused", "left-out") or m["schema"] not in ("fails", "passes"):
            fail(f"{m['file']}: bad manifest entry {m}")
        path = inv / m["file"]
        if not path.exists():
            continue
        try:
            instance = json.loads(path.read_bytes().decode("utf-8-sig"))
        except ValueError:
            passes = False
        else:
            passes = not errors_of(LTDEF, instance)
        if passes and m["schema"] == "fails":
            fail(f"{m['file']} passes the schema but the manifest says it fails")
        if not passes and m["schema"] == "passes":
            fail(f"{m['file']} fails the schema but the manifest says it passes")
        checked["ltdef invalid"] += 1


# ----------------------------------------------------------------- ltproj ---
def pj(kind, version=1):
    return f"urn:llandoweditor:spec:ltproj:{kind}:{version}"


BY_NAME = {
    "project.json": "project",
    "summary.json": "summary",
    "comments.json": "comments",
    "bookmarks.json": "bookmarks",
    "bank-groups.json": "bank-groups",
    "mirror-ranges.json": "mirror-ranges",
    "map-states.json": "map-states",
    "map-sequences.json": "map-sequences",
    "map-flags.json": "map-flags",
    "map-joins.json": "map-joins",
    "view.json": "view",
    "identity.json": "identity",
    "version-identity.json": "version-identity",
    "diagnostics.json": "diagnostics",
    "checksums.json": "checksums",
    "version-details.json": "version-details",
    "receipts.json": "receipts",
    "backup.json": "backup",
    "versions.json": "versions",
    "packs.json": "packs",
    "attachments.json": "attachments",
    "ltdyno-links.json": "run-links",
}


def check_ltv(path, where):
    data = path.read_bytes()
    if data[:8] != b"LTVBLOB1":
        return fail(f"{where}: bad magic")
    (hlen,) = struct.unpack("<I", data[8:12])
    if hlen > 65536 or 12 + hlen > len(data):
        return fail(f"{where}: bad header length {hlen}")
    header = json.loads(data[12:12 + hlen].decode("utf-8"))
    check_instance(pj("ltv-header"), header, where)
    body = data[12 + hlen:]
    if header.get("kind") == "full":
        if len(body) != header["length"]:
            fail(f"{where}: full body is {len(body)} bytes, header says {header['length']}")
        elif hashlib.sha256(body).hexdigest() != header["sha256"]:
            fail(f"{where}: full body does not match the header's sha256")
    elif header.get("kind") == "delta":
        pos = 0
        for _ in range(header["ranges"]):
            if pos + 12 > len(body):
                return fail(f"{where}: delta body is cut short")
            off, n = struct.unpack("<QI", body[pos:pos + 12])
            pos += 12 + 2 * n
            if n < 1 or pos > len(body):
                return fail(f"{where}: bad delta record")
        if pos != len(body):
            fail(f"{where}: bytes after the last delta record")
    checked["ltv"] += 1


def check_journal(path, where):
    lines = path.read_bytes().split(b"\n")
    if lines and lines[-1] == b"":
        lines.pop()
    elif lines:
        fail(f"{where}: last line is not LF-terminated")
    if not lines:
        fail(f"{where}: missing journal header")
    base = None
    for i, line in enumerate(lines):
        text, _, check = line.rpartition(b" ")
        if hashlib.sha256(text).hexdigest()[:16].encode() != check:
            fail(f"{where}: line {i + 1}: check value does not match")
            continue
        obj = json.loads(text.decode("utf-8"))
        if check_instance(pj("journal-header" if i == 0 else "journal-record"), obj, f"{where}:{i + 1}") and i == 0:
            base = obj["baseVersionId"]
        checked["journal lines"] += 1
    return base


def check_drafts(index, journals, where):
    versions = {v["versionId"] for v in index["versions"]}
    bases, names = set(), set()
    for draft in index["workingDrafts"]:
        base, name = draft["versionId"], draft["journal"]
        if name in names or base in bases or base not in versions:
            fail(f"{where}: draft uses a repeated journal or a repeated or unknown base version")
        if journals.get(name) != base:
            fail(f"{where}: working/{name} missing or does not match draft {base}")
        names.add(name)
        bases.add(base)
    if index["workingBaseVersionId"] not in bases:
        fail(f"{where}: missing default working draft")


def check_project(root):
    where = root.relative_to(ROOT).as_posix()
    draft_index = None
    journals = {}
    for path in sorted(root.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(root).as_posix()
        name = path.name
        label = f"{where}/{rel}"
        if name.endswith(".ltv"):
            check_ltv(path, label)
        elif re.fullmatch(r"working/journal(-[0-9a-f]{32})?", rel):
            journals[name] = check_journal(path, label)
        elif name.endswith(".json"):
            # A resize backup holds copies under the paths they had in the project.
            inner = re.sub(r"^backups/[^/]+/files/", "", rel)
            if re.fullmatch(r"attachments/[^/]+/.+", inner):
                continue  # the user's own file, of any name and any shape
            if inner.startswith("packs/") and name != "packs.json":
                kind = "pack"
            else:
                kind = BY_NAME.get(name)
            if kind is None:
                fail(f"{label}: no schema is known for a file of this name")
                continue
            instance = load_json(path)
            # The schemas describe what is written. A reader also takes lower numbers (LTPROJ.md section 5).
            version = {"pack": 4, "versions": 2, "attachments": 2, "bank-groups": 2}.get(kind, 1)
            # The test projects keep the lower numbers of LlandowEditor 0.0.11: the same shape with less in it.
            if FIXTURES in root.parents and instance.get("schemaVersion") in range(1, version):
                instance = {**instance, "schemaVersion": version}
            if check_instance(pj(kind, version), instance, label):
                checked["project files"] += 1
                if rel == "versions/versions.json" and instance.get("workingDrafts"):
                    draft_index = instance
    if draft_index is not None:
        check_drafts(draft_index, journals, where)


def projects():
    tables = {"state": "ready", "maps": [], "dtcs": [
        {"code": "00069", "state": "enabled", "address": 8, "length": 2, "maskAddress": 10},
        {"code": "P0101", "state": "disabled", "address": None},
    ]}
    report = {"schemaVersion": 1, "entries": [
        {"elementId": "flash", "sha256": "a" * 64, "length": 16, "tables": tables},
    ]}
    if check_instance(pj("diagnostics"), report, "saved diagnostic codes"):
        checked["project files"] += 1
    tables["state"] = "unavailable"
    if not errors_of(pj("diagnostics"), report):
        fail("A diagnostic report must be complete")
    tables["state"] = "ready"
    del tables["dtcs"][0]["length"]
    if not errors_of(pj("diagnostics"), report):
        fail("A diagnostic code address must have a length")
    pack = load_json(SPEC / "ltproj/examples/reversed-rows.pack.json")
    if check_instance(pj("pack", 4), pack, "reversed-rows.pack.json"):
        checked["project files"] += 1
    pack["maps"][0]["yAxis"]["encoding"] = "add"
    if check_instance(pj("pack", 4), pack, "cumulative breakpoints"):
        checked["project files"] += 1
    for version in (1, 2, 3):
        if not errors_of(pj("pack", 4), {**pack, "schemaVersion": version}):
            fail(f"The pack schema accepted schemaVersion {version}, which no writer writes")
    index = load_json(SPEC / "ltproj/examples/Example.ltproj/versions/versions.json")
    check_instance(pj("versions", 2), index, "one working copy")
    if not errors_of(pj("versions", 2), {**index, "schemaVersion": 1}):
        fail("The version index schema accepted schemaVersion 1, which no writer writes")
    index.update(workingDrafts=[
        {"versionId": index["workingBaseVersionId"], "journal": "journal"},
        {"versionId": index["originalVersionId"], "journal": "journal-" + "a" * 32},
    ])
    check_instance(pj("versions", 2), index, "two working drafts")
    index["workingDrafts"][1]["journal"] = "../journal"
    if not errors_of(pj("versions", 2), index):
        fail("Version index schema 2 accepted an unsafe draft path")
    built = load_json(SPEC / "ltproj/examples/built-from-parts.versions.json")
    if check_instance(pj("versions", 2), built, "built-from-parts.versions.json"):
        checked["project files"] += 1
    built["versions"][-1]["builtFromParts"]["parts"].pop()
    if not errors_of(pj("versions", 2), built):
        fail("The version index schema accepted a version built from one part")
    entry = {
        "attachmentId": "test-run", "fileName": "run.ltlog", "addedAt": "2026-01-01T12:00:00Z",
        "length": 128, "sha256": "a" * 64, "kind": "projectLog", "versionId": "tested",
        "log": {"elementId": "flash", "binarySha256": "b" * 64,
                "info": {"originalName": "run.csv", "format": "CSV", "durationMs": 9000, "channels": 3}}
    }
    files = {"schemaVersion": 2, "attachments": [entry]}
    check_instance(pj("attachments", 2), files, "native project log")
    if not errors_of(pj("attachments", 2), {**files, "schemaVersion": 1}):
        fail("The attachment schema accepted schemaVersion 1, which no writer writes")
    del entry["log"]["binarySha256"]
    if not errors_of(pj("attachments", 2), files):
        fail("Attachment schema 2 accepted an unspecified tested binary")
    link = {
        "run": {"id": "0f8fad5b-d9cb-469f-a165-70867728950e", "name": "Run 1", "startedUtcMs": 1767268800000,
                "fingerprint": "A" * 64},
        "versionId": "tested", "elementId": "flash", "binarySha256": "b" * 64,
    }
    links = {"schemaVersion": 1, "projectId": "example", "links": [link]}
    if check_instance(pj("run-links"), links, "power run links"):
        checked["project files"] += 1
    if not errors_of(pj("run-links"), {**links, "links": [{**link, "samples": []}]}):
        fail("The run link schema accepted a key the editor refuses")
    if not errors_of(pj("run-links"), {**links, "links": [{**link, "run": {**link["run"], "name": " "}}]}):
        fail("The run link schema accepted a blank run name")
    groups = load_json(SPEC / "ltproj/examples/bank-groups.json")
    if check_instance(pj("bank-groups", 2), groups, "bank-groups.json"):
        checked["project files"] += 1
    if not errors_of(pj("bank-groups", 2), {**groups, "schemaVersion": 1}):
        fail("The bank group schema accepted schemaVersion 1, which no writer writes")
    if not errors_of(pj("bank-groups", 2), {**groups, "groups": [{**groups["groups"][0], "keepInStep": "yes"}]}):
        fail("The bank group schema accepted a keepInStep that is not true or false")
    joins = load_json(SPEC / "ltproj/examples/map-joins.json")
    if check_instance(pj("map-joins"), joins, "map-joins.json"):
        checked["project files"] += 1
    rows, high_low = joins["joins"]
    for what, join in (
        ("a key the editor refuses", {**rows, "note": ""}),
        ("a rows join with a value block", {**rows, "value": high_low["value"]}),
        ("a bytes join without a value block", {k: v for k, v in high_low.items() if k != "value"}),
        ("a bytes join of three maps", {**high_low, "members": high_low["members"] + [["example-maps", "third"]]}),
        ("a join of one map", {**rows, "members": rows["members"][:1]}),
        ("a map twice in one join", {**rows, "members": rows["members"][:1] * 2}),
        ("a factor of 0", {**high_low, "value": {**high_low["value"], "factor": 0}}),
    ):
        if not errors_of(pj("map-joins"), {**joins, "joins": [join]}):
            fail(f"The map join schema accepted {what}")
    for base in (SPEC / "ltproj" / "examples", FIXTURES):
        if base.exists():
            for p in sorted(base.glob("*.ltproj")):
                check_project(p)


# ---------------------------------------------------------------- .ltpack ---
LTPACK = "urn:llandoweditor:spec:ltpack:1"


def ltpack_example():
    where = "ltpack/examples/ltpack.json"
    manifest = load_json(SPEC / where)
    if not check_instance(LTPACK, manifest, where):
        return
    # The manifest describes the example project as it is: the same files, each with its SHA-256.
    project = SPEC / "ltproj" / "examples" / manifest["projectFolder"]
    on_disk = sorted(p.relative_to(project).as_posix() for p in project.rglob("*") if p.is_file())
    if [f["path"] for f in manifest["files"]] != on_disk:
        fail(f"{where}: the files listed are not the files of {manifest['projectFolder']}")
    for f in manifest["files"]:
        path = project / f["path"]
        if path.is_file() and hashlib.sha256(path.read_bytes()).hexdigest() != f["sha256"]:
            fail(f"{where}: {f['path']} does not have the SHA-256 listed")
    # What a reader refuses and the schema can say.
    outside = manifest["files"] + [{"path": "../outside", "sha256": "0" * 64}]
    for change in ({"formatVersion": 2}, {"somethingNew": True}, {"files": outside}, {"projectFolder": "Example"}):
        if not errors_of(LTPACK, {**manifest, **change}):
            fail(f"The pack manifest schema accepted a bad {next(iter(change))}")
    checked["pack manifests"] += 1


def main():
    ltdef_examples()
    projects()
    ltpack_example()
    summary = ", ".join(f"{v} {k}" for k, v in checked.items())
    if failures:
        print(f"\n{len(failures)} problem(s). Checked: {summary}")
        return 1
    if not QUIET:
        print(f"OK. Checked: {summary}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
