#!/usr/bin/env python3
"""Publish signed Llandow Editor updates to a local or mounted updates directory.

Requires Python 3.11+ and cryptography. Windows account keys and MSI
publication require Windows with pywin32.
Keep the private key outside the website and source tree. Run init once, then
embed the public hex file in editor builds. Publish only verified release builds
from the open editor workspace. The last step switches latest.json.

Examples (replace KEY and PIN with file paths, DIR with the updates directory)
  --key KEY --public PIN init
  --key KEY --public PIN --updates DIR empty
  --key KEY --public PIN --updates DIR editor --edition open --target windows-x86_64 --format exe --version 1.2.3 llandoweditor.exe
"""
import argparse
import getpass
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import sys
import subprocess
import zipfile

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives import serialization as ser
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

if __package__:
    from .release_scan import scan
    from . import release_source
else:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from release_scan import scan
    import release_source

BASE = "https://llandoweditor.tuning.wales/updates/files/"
MANIFEST_LIMIT = 256 << 10
EDITOR_LIMIT = 512 << 20
FORMATS = {"windows": ("exe", "msi"), "linux": ("appimage", "bin"), "macos": ("dmg", "bin")}
ARCHES = ("x86_64", "aarch64")
DPAPI = b"LlandowEditor-DPAPI-v1\n"


def require(ok, message):
    if not ok:
        raise ValueError(message)


def protect(data, *, decrypt=False):
    try:
        import win32crypt
        import pywintypes
    except ImportError as e:
        raise ValueError("Windows DPAPI keys require pywin32. For portable keys use init --pem.") from e
    try:
        if decrypt:
            return win32crypt.CryptUnprotectData(data, None, None, None, 1)[1]
        return win32crypt.CryptProtectData(data, "Llandow Editor updates", None, None, None, 1)
    except pywintypes.error as e:
        raise ValueError("Cannot access the key with Windows DPAPI. Use the original signing account.") from e


def public_hex(key):
    return key.public_key().public_bytes(ser.Encoding.Raw, ser.PublicFormat.Raw).hex()


def init(args):
    require(not args.key.exists() and not args.public.exists(), "Refusing to overwrite an existing key or pin.")
    key = Ed25519PrivateKey.generate()
    if args.pem or os.name != "nt":
        password = getpass.getpass("New signing passphrase: ")
        require(password and password == getpass.getpass("Confirm passphrase: "), "Enter matching, non-empty passphrases.")
        encrypted = key.private_bytes(ser.Encoding.PEM, ser.PrivateFormat.PKCS8, ser.BestAvailableEncryption(password.encode()))
    else:
        encrypted = DPAPI + protect(key.private_bytes(ser.Encoding.Raw, ser.PrivateFormat.Raw, ser.NoEncryption()))
    args.key.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    args.public.parent.mkdir(parents=True, exist_ok=True)
    with open(args.key, "xb", opener=lambda p, f: os.open(p, f, 0o600)) as file:
        file.write(encrypted)
    with args.public.open("x", encoding="ascii") as file:
        file.write(public_hex(key) + "\n")
    print(f"Ed25519 public key written to {args.public}")


def load_key(args):
    blob = args.key.read_bytes()
    if blob.startswith(DPAPI):
        key = Ed25519PrivateKey.from_private_bytes(protect(blob[len(DPAPI):], decrypt=True))
    else:
        require(blob.startswith(b"-----BEGIN ENCRYPTED PRIVATE KEY-----"), "Expected an encrypted signing key.")
        key = ser.load_pem_private_key(blob, getpass.getpass("Signing passphrase: ").encode())
    require(isinstance(key, Ed25519PrivateKey) and public_hex(key) == args.public.read_text("ascii").strip(),
            "Signing key does not match the editor's pinned public key.")
    return key


def version(value):
    require(isinstance(value, str) and re.fullmatch(r"(?:0|[1-9][0-9]{0,19})(?:\.(?:0|[1-9][0-9]{0,19})){2}", value),
            "Use a stable major.minor.patch version.")
    parts = tuple(map(int, value.split(".")))
    require(max(parts) < 2**64, "Version component out of range.")
    return parts


def msi_version(path):
    """Read the MSI Property table without launching the installer."""
    require(os.name == "nt", "MSI publication requires Windows to verify ProductVersion.")
    try:
        import pythoncom
        import pywintypes
        from win32com.client.dynamic import Dispatch
    except ImportError as e:
        raise ValueError("MSI publication requires pywin32 to verify ProductVersion.") from e
    try:
        installer = Dispatch("WindowsInstaller.Installer")
        database = installer.OpenDatabase(str(path.resolve()), 0)  # msiOpenDatabaseModeReadOnly
        view = database.OpenView("SELECT `Value` FROM `Property` WHERE `Property`='ProductVersion'")
        view.Execute()
        row = view.Fetch()
        require(row is not None, "Missing MSI ProductVersion.")
        # StringData is an indexed COM property. Dynamic dispatch otherwise
        # treats it as a method and fails with DISP_E_MEMBERNOTFOUND.
        field = row._oleobj_.GetIDsOfNames("StringData")
        return row._oleobj_.Invoke(field, 0, pythoncom.DISPATCH_PROPERTYGET, True, 1)
    except pywintypes.com_error as e:
        raise ValueError("Cannot read MSI ProductVersion with Windows Installer.") from e


def check_editor(data, release, path):
    system, arch = release["target"].split("-")
    fmt = release["format"]
    require(fmt in FORMATS[system], "Wrong package format for this platform.")
    if fmt == "msi":
        valid = data[:8] == bytes.fromhex("d0cf11e0a1b11ae1")
    elif fmt == "dmg":
        valid = data[-512:-508] == b"koly"
    elif system == "windows":
        offset = int.from_bytes(data[60:64], "little")
        machine = b"\x64\x86" if arch == "x86_64" else b"\x64\xaa"
        valid = data[:2] == b"MZ" and data[offset:offset + 6] == b"PE\0\0" + machine
    elif system == "linux":
        machine = b"\x3e\0" if arch == "x86_64" else b"\xb7\0"
        valid = (data[:6] == b"\x7fELF\x02\x01" and data[18:20] == machine
                 and (data[8:11] in (b"AI\x01", b"AI\x02")) == (fmt == "appimage"))
    else:
        cpu = b"\x07" if arch == "x86_64" else b"\x0c"
        valid = data[:8] == b"\xcf\xfa\xed\xfe" + cpu + b"\0\0\x01"
    require(valid, "The file header does not match the chosen target or format.")
    if fmt == "msi":
        actual = msi_version(path)
        require(actual in (release["version"], release["version"] + ".0"),
                f"MSI ProductVersion {actual!r} does not match --version.")
    if fmt in ("exe", "bin"):
        require(data.find(b"LlandowEditor-package:portable:") >= 0, "Expected a portable editor build.")
        marker = f"LlandowEditor-release:{release['version']}:".encode()
        require(data.find(marker) >= 0, "The editor's embedded version does not match --version.")


def read_feed(path, key):
    with path.open("rb") as stream:
        data = stream.read(MANIFEST_LIMIT + 1)
    require(len(data) <= MANIFEST_LIMIT, "Oversized manifest.")
    try:
        envelope = json.loads(data)
        payload = envelope["payload"].encode()
        key.public_key().verify(bytes.fromhex(envelope["signature"]), payload)
        feed = json.loads(payload)
        require(set(feed) == {"schema", "editors", "plugins"} and feed["schema"] == 1
                and all(isinstance(feed[k], list) for k in ("editors", "plugins")), "Unexpected manifest schema.")
        return feed
    except (InvalidSignature, ValueError, TypeError, KeyError, AttributeError) as e:
        raise ValueError("Existing manifest is invalid or signed by another key.") from e


def sign(feed, key):
    payload = json.dumps(feed, separators=(",", ":"), sort_keys=True)
    envelope = {"payload": payload, "signature": key.sign(payload.encode()).hex()}
    data = (json.dumps(envelope, separators=(",", ":")) + "\n").encode()
    require(len(data) <= MANIFEST_LIMIT, "Release manifest would exceed 256 KiB.")
    return data


def prepare(args, feed):
    """Publish the editor and its exact source. Other products have separate feeds."""
    if args.command == "empty":
        return []
    version(args.version)
    require(not feed["plugins"], "Use the dedicated package service for other product types.")
    record = dict(version=args.version, target=args.target, format=args.format, edition=args.edition)
    entries = feed["editors"]
    old = next((e for e in entries if all(record[k] == e[k] for k in ("target", "edition", "format"))), None)
    if old:
        require(version(old["version"]) < version(args.version), "The release must be newer than the published version.")
        entries.remove(old)
    with args.path.open("rb") as stream:
        data = stream.read(EDITOR_LIMIT + 1)
    require(0 < len(data) <= EDITOR_LIMIT, "Invalid release size.")
    check_editor(data, record, args.path)
    if args.catalogue_only:
        require(args.format == "exe", "Catalogue-only publication is for the portable open Windows editor.")
        record["catalogue_only"] = True
    if args.format in ("exe", "bin"):
        require(args.public.read_bytes().strip() in data, "The portable editor was built with a different update key.")
    digest = hashlib.sha256(data).hexdigest()
    receipt = None
    if args.format == "exe":
        with args.path.with_suffix(".build.json").open("rb") as stream:
            receipt = json.loads(stream.read(4 << 20))
        require(isinstance(receipt, dict) and set(receipt) == {"version", "editor_sha256", "inputs", "source_sha256"}
                and receipt["version"] == args.version and receipt["editor_sha256"] == digest
                and isinstance(receipt["inputs"], dict), "Build receipt mismatch. Rebuild the open editor.")
    scan({"editor." + args.format: data})
    source = release_source.archive(args.version, args.path.with_suffix(".source.zip"), receipt)
    name = digest + "." + args.format
    record.update(size=len(data), url=BASE + name, sha256=digest, source_sha256=hashlib.sha256(source).hexdigest())
    entries.append(record)
    return [(args.updates / "files" / name, data),
            (args.updates.parent / "downloads" / f"llandoweditor-{args.version}-source.zip", source)]


def publish(args, key):
    root = args.updates
    latest = root / "latest.json"
    if args.command == "empty":
        require(not latest.exists(), "Refusing to reset an existing feed.")
        feed = {"schema": 1, "editors": [], "plugins": []}
    else:
        feed = read_feed(latest, key)
    # Never scan one file and upload a second read of it.
    assets = prepare(args, feed)
    if args.check_only:
        print("Release checks passed. Nothing published.")
        return
    manifest = sign(feed, key)
    lock = root / ".publishing"
    staged = []
    try:
        for i, (destination, data) in enumerate([*assets, (latest, manifest)]):
            destination.parent.mkdir(exist_ok=True)
            tmp = lock / f"{i}.tmp"
            existing = destination != latest and destination.exists()
            if not existing:
                staged.append((tmp, destination))
                with tmp.open("xb") as stream:
                    shutil.copyfileobj(io.BytesIO(data), stream)
                    stream.flush()
                    os.fsync(stream.fileno())
            with (destination if existing else tmp).open("rb") as current:
                require(hashlib.file_digest(current, "sha256").digest() == hashlib.sha256(data).digest(),
                        "Unexpected contents at the published file path.")
        for tmp, destination in staged:
            tmp.replace(destination)
    finally:
        for tmp, _ in staged:
            tmp.unlink(missing_ok=True)
    print("Published verified releases.")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--key", required=True, type=Path, help="private signing key outside the web root")
    parser.add_argument("--public", required=True, type=Path, help="public hex pin used by the editor")
    parser.add_argument("--updates", type=Path, help="directory served at /updates/ (required except for init)")
    parser.add_argument("--check-only", action="store_true", help="verify the proposed release without signing or uploading")
    commands = parser.add_subparsers(dest="command", required=True)
    init_cmd = commands.add_parser("init", help="create a signing key and pin once, using Windows DPAPI or encrypted PEM")
    init_cmd.add_argument("--pem", action="store_true", help="use passphrase-protected PEM even on Windows")
    commands.add_parser("empty", help="create the initial signed empty latest.json")
    editor = commands.add_parser("editor", help="publish a newer verified editor build")
    editor.add_argument("--edition", required=True, choices=("open",))
    editor.add_argument("--target", required=True, choices=[f"{os_}-{a}" for os_ in FORMATS for a in ARCHES])
    editor.add_argument("--format", required=True, choices=sorted({f for formats in FORMATS.values() for f in formats}))
    editor.add_argument("--version", required=True)
    editor.add_argument("--catalogue-only", action="store_true",
                        help="Label a portable open Windows build as unsigned by Authenticode.")
    editor.add_argument("path", type=Path)
    args = parser.parse_args(argv)
    try:
        require(args.key.resolve() != args.public.resolve(), "Use separate private and public key paths.")
        if args.updates:
            require(all(not p.resolve().is_relative_to(args.updates.resolve()) for p in (args.key, args.public)),
                    "Keep both key files outside the updates directory.")
        if args.command == "init":
            init(args)
            return
        require(args.updates, "Specify --updates before the command.")
        key = load_key(args)
        if args.check_only:
            publish(args, key)
        else:
            args.updates.mkdir(parents=True, exist_ok=True)
            lock = args.updates / ".publishing"
            lock.mkdir()
            try:
                publish(args, key)
            finally:
                lock.rmdir()
    except (OSError, zipfile.BadZipFile, KeyError, TypeError, json.JSONDecodeError, subprocess.SubprocessError):
        parser.error("Could not verify or publish all release files. Check the inputs and publication lock.")
    except ValueError as e:
        parser.error(str(e))


if __name__ == "__main__":
    main()
