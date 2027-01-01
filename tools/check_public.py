#!/usr/bin/env python3
"""Check committed or staged public source using Git objects, independent of the working copy."""
import argparse
import io
import os
from pathlib import Path
import re
import subprocess
import sys

if __package__:
    from .release_scan import scan
    from .release_source import INVENTORY
else:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from release_scan import scan
    from release_source import INVENTORY


class Blocked(Exception):
    """A diagnostic safe for local hooks and CI logs."""


def git(*args, data=b""):
    # No smudge filters, external diffs, replacement objects, pagers or network fetches.
    # Keep Git's real index location, including a temporary index for partial commits.
    env = dict(os.environ, GIT_NO_REPLACE_OBJECTS="1", GIT_NO_LAZY_FETCH="1", GIT_TERMINAL_PROMPT="0",
               GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_COUNT="0")
    env.pop("GIT_CONFIG_PARAMETERS", None)
    result = subprocess.run(["git", "--no-pager", "-c", "core.fsmonitor=false", *args],
                            input=data, capture_output=True, env=env)
    if result.returncode:
        raise Blocked("Could not read local Git objects. Fetch the full history before trying again.")
    return result.stdout


def oid(raw):
    if not re.fullmatch(rb"[0-9a-f]{40}(?:[0-9a-f]{24})?", raw):
        raise Blocked("Invalid Git object ID.")
    return raw.decode("ascii")


def check(files, label):
    try:
        scan(files)
    except ValueError as error:
        # The scanner reports rule names and locations only.
        raise Blocked(f"{label}\n{error}") from None


def snapshot(commit, seen):
    """Check each exact path/blob pair once. A rename needs a fresh path check."""
    staged = commit is None
    listing = git("ls-files", "--stage", "--full-name", "-z") if staged else git("ls-tree", "-rz", "--full-tree", commit)
    entries = {}
    for row in listing.split(b"\0"):
        if not row:
            continue
        fields, raw_name = row.split(b"\t", 1)
        mode, second, third = fields.split()
        if mode not in (b"100644", b"100755") or (third != b"0" if staged else second != b"blob"):
            raise Blocked("Resolve conflicts and remove links or nested repositories from the public tree.")
        name = raw_name.decode("utf-8")
        obj = oid(second if staged else third)
        if (name, obj) not in seen:
            entries[name] = obj
            seen.add((name, obj))
    if not entries:
        return {}
    batch = io.BytesIO(git("cat-file", "--batch", data="".join(f"{v}\n" for v in entries.values()).encode()))
    files = {}
    for name, expected in entries.items():
        obj, kind, length = batch.readline().split()
        if oid(obj) != expected or kind != b"blob":
            raise Blocked("Missing Git blob.")
        files[name] = batch.read(int(length))
        if batch.read(1) != b"\n":
            raise Blocked("Incomplete Git blob.")
    return files


def check_index():
    files = snapshot(None, set())
    if INVENTORY not in files or files[INVENTORY].decode("utf-8").splitlines() != sorted(files):
        raise Blocked(f"Staged paths differ from {INVENTORY}. Review the changes and stage the sorted inventory.")
    check(files, "Staged source")


def commit_object(tip, batch):
    """Check annotations before following tags to a commit."""
    while git("cat-file", "-t", tip).strip() == b"tag":
        tag = git("cat-file", "tag", tip)
        batch[f"{tip}/tag-message.txt"] = tag
        tip = oid(tag.split(b"\n", 1)[0].removeprefix(b"object "))
    return oid(git("rev-parse", "--verify", tip + "^{commit}").strip())


def outgoing(updates):
    seen = set()
    checked = set()
    batch = {}
    size = 0
    for tip, base in updates:
        if not tip.strip("0"):  # Deleting a reference sends no new objects.
            continue
        if git("rev-parse", "--is-shallow-repository").strip() != b"false":
            raise Blocked("The public history check needs a full clone.")
        tip = commit_object(tip, batch)
        exclude = ["^" + base] if base.strip("0") else []
        commits = git("rev-list", tip, *exclude, "--").splitlines()
        # Also validate a tip moved back to a commit already on the remote.
        for raw in commits or [tip.encode()]:
            commit = oid(raw)
            if commit in checked:
                continue
            checked.add(commit)
            # Isolate each commit's paths from the message and other snapshots.
            # Batch the scanner calls so reviewing a branch takes one invocation
            # for many commits, even on systems with slow process creation.
            message = commit_message(commit)
            batch[f"{commit}/commit-message.txt"] = message
            size += len(message)
            for name, data in snapshot(commit, seen).items():
                batch[f"{commit}/source/{name}"] = data
                size += len(data)
            if size > 32 << 20 or len(batch) >= 2500:
                check(batch, "Outgoing history")
                batch = {}
                size = 0
    if batch:
        check(batch, "Outgoing history")


def commit_message(commit):
    return git("cat-file", "commit", commit).partition(b"\n\n")[2]


def push_refs(lines):
    for line in lines:
        _, local, remote_ref, remote = line.split()
        tip, base = oid(local), oid(remote)
        if tip.strip("0"):
            check({"ref-name.txt": remote_ref}, "Public reference")
        yield tip, base


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--staged", action="store_true", help="check the full Git index")
    mode.add_argument("--push", action="store_true", help="read pre-push updates on stdin and check all outgoing commits")
    mode.add_argument("--base", help="also check all commits introduced since this full object ID")
    args = parser.parse_args()
    try:
        if args.staged:
            check_index()
        elif args.push:
            outgoing(push_refs(sys.stdin.buffer))
        else:
            head = oid(git("rev-parse", "--verify", "HEAD").strip())
            if args.base:
                outgoing([(head, oid(args.base.encode("ascii")))])
            else:
                files = {f"source/{path}": data for path, data in snapshot(head, set()).items()}
                files["commit-message.txt"] = commit_message(head)
                check(files, f"Commit {head[:12]}")
    except Blocked as error:
        print(f"Public source check failed. {error}", file=sys.stderr)
        return 1
    except (OSError, ValueError, OverflowError):
        print("Public source check failed. Could not read Git input.", file=sys.stderr)
        return 1
    print("Public source check passed.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
