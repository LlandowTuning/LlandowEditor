"""Check a benchmark report (llandoweditor --bench out.json) against the
performance bar, and fail when it is missed.

    python packaging/ci/check_bench.py out.json [--strict-frames]

The bar:
  - open 8 MiB < 300 ms
  - scroll/pan/zoom and cursor moves hold 60 fps
  - find-all < 150 ms on 8 MiB
  - keypress-to-paint < 16 ms

How each is measured here:
  - open: reading the file plus our first frame (load_ms + first_frame_ui_ms).
    Window and GPU start-up are the operating system's and are reported, not
    gated: on a shared CI runner with a software renderer they say nothing
    about the editor.
  - 60 fps and keypress-to-paint: the 95th percentile of our own work per
    frame (ui_ms) in every scripted phase must be under 16 ms. With
    --strict-frames, eframe's whole-frame CPU time (frame_cpu_ms, including
    tessellation and render submission) must also be under 16.7 ms; use that
    on a reference machine with a real GPU.
  - find-all: every find in the report, each pattern kind, under 150 ms.

Writes a Markdown table to $GITHUB_STEP_SUMMARY when that is set.
"""

import json
import os
import sys

OPEN_MS = 300.0
FIND_MS = 150.0
UI_FRAME_MS = 16.0
FRAME_CPU_MS = 1000.0 / 60.0


def check(report, strict_frames):
    rows, failures = [], []

    def gate(name, value, limit):
        ok = value < limit
        rows.append((name, "%.2f ms" % value, "< %.1f ms" % limit, "pass" if ok else "FAIL"))
        if not ok:
            failures.append("%s: %.2f ms, limit %.1f ms" % (name, value, limit))

    def note(name, value):
        rows.append((name, "%.2f ms" % value, "reported", ""))

    if "error" in report:
        return [("run", report["error"], "", "FAIL")], ["the benchmark did not finish: " + report["error"]]

    o = report["open"]
    gate("open: read + first frame", o["load_ms"] + o.get("first_frame_ui_ms", 0.0), OPEN_MS)
    note("open: window and GPU ready", o.get("window_and_gpu_ready_ms", 0.0))
    note("open: interactive", o.get("interactive_ms", 0.0))

    f = report["find_all"]
    gate("find-all: 4-byte pattern (worst of 5)", f["worst_ms"], FIND_MS)
    gate("find-all: dense single byte", f["dense_single_byte_ms"], FIND_MS)
    gate("find-all: absent 8-byte pattern", f["absent_8byte_ms"], FIND_MS)
    for name, r in report.get("find_patterns_16bit", {}).items():
        gate("find 16-bit: " + name, r["ms"], FIND_MS)

    for p in report["phases"]:
        if p["name"] == "warmup":
            continue
        gate("frame p95 ui: " + p["name"], p["ui_ms"]["p95"], UI_FRAME_MS)
        if strict_frames:
            gate("frame p95 cpu: " + p["name"], p["frame_cpu_ms"]["p95"], FRAME_CPU_MS)
        else:
            note("frame p95 cpu: " + p["name"], p["frame_cpu_ms"]["p95"])
    return rows, failures


def main(argv):
    args = [a for a in argv if not a.startswith("--")]
    if len(args) != 1:
        sys.exit(__doc__)
    with open(args[0], encoding="utf-8") as fh:
        report = json.load(fh)
    rows, failures = check(report, "--strict-frames" in argv)

    title = "Performance: %s on %s (%s bytes, %s build)" % (
        report.get("source", "?"), report.get("os", "?"), report.get("bytes", "?"), report.get("build", "?"))
    lines = ["### " + title, "", "| Measure | Value | Bar | |", "|---|---|---|---|"]
    lines += ["| %s | %s | %s | %s |" % r for r in rows]
    text = "\n".join(lines) + "\n"
    print(text)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as fh:
            fh.write(text + "\n")
    if failures:
        print("Performance bar missed:\n  " + "\n  ".join(failures), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
