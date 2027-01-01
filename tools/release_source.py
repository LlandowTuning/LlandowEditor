"""Assemble public source from an explicit inventory. No VCS history or build directories."""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile

if __package__:
    from .release_scan import scan
else:
    from release_scan import scan

ROOT = Path(__file__).resolve().parents[1]
INVENTORY = "tools/source-files.txt"
EMBEDDED = {"CHANGELOG.md", "Cargo.lock", "Cargo.toml", "LICENSE", "PLUGIN-EXCEPTION.md", "THIRD-PARTY-NOTICES.md"}


def public_paths():
    result = subprocess.run(["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z"],
                            cwd=ROOT, capture_output=True, check=True)
    paths = set()
    for raw in result.stdout.split(b"\0"):
        if not raw:
            continue
        name = raw.decode("utf8")
        path = ROOT / name
        if path.is_symlink() or path.resolve() != path or not path.resolve().is_relative_to(ROOT):
            raise ValueError("Links are not permitted in release source.")
        if not path.exists():  # Tracked deletions
            continue
        parts = name.split("/")
        if (not path.is_file() or not re.fullmatch(r"[A-Za-z0-9_./+ -]+", name)
                or any(part.lower() in ("", "..", ".", ".git", "target", "internal", "node_modules") for part in parts)
                or len(parts) > 1 and parts[0] not in {".github", ".githooks", "crates", "docs", "fuzz", "packaging", "spec", "tools"}
                or path.suffix.lower() not in {"", ".md", ".txt", ".toml", ".lock", ".rs", ".json", ".ltdef", ".yml",
                                              ".py", ".sh", ".ttf", ".png", ".hex", ".csv", ".bin", ".ltv"}
                or path.stat().st_size > 16 << 20):
            raise ValueError("Unexpected path, size or file type in the public tree. Review the working copy.")
        paths.add(name)
    if len({name.casefold() for name in paths}) != len(paths):
        raise ValueError("Case-insensitive filename collision.")
    return paths


def snapshot():
    paths = public_paths()
    expected = (ROOT / INVENTORY).read_text("utf8").splitlines()
    if sorted(paths) != expected or not EMBEDDED.union({INVENTORY, "packaging/update-public-key.hex"}) <= paths:
        raise ValueError("Public file inventory changed. Review git status and tools/source-files.txt before building.")
    return {name: (ROOT / name).read_bytes() for name in expected}


def build_inputs(files):
    return {name: hashlib.sha256(data).hexdigest() for name, data in files.items()
            if name in EMBEDDED or name.startswith(("crates/", "packaging/"))}


def licences():
    with tempfile.TemporaryDirectory() as tmp:
        output = Path(tmp) / "licences.md"
        for command in ([".github/scripts/check_links.py"],
                        ["tools/third_party_licences.py", "--check", "--full", str(output)]):
            result = subprocess.run([sys.executable, "-B", *command], cwd=ROOT, capture_output=True)
            if result.returncode:
                raise ValueError("Public link or licence check failed. Review the repository checks locally.")
        return output.read_bytes()


def archive(version, source_path=None, receipt=None):
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError("Invalid release version.")
    files = snapshot()
    # The examples have their own workspace. They remain available to SDK
    # developers in Git, but the editor distribution ships no plugin code.
    files = {k: v for k, v in files.items() if not k.startswith("crates/le-ext-sdk/examples/")}
    if any(Path(k).name.lower() == "plugin.toml" or k.lower().endswith((".wasm", ".ltplugin", ".dll", ".exe")) for k in files):
        raise ValueError("A separate plugin or binary was found in the editor source.")
    files[INVENTORY] = ("\n".join(sorted(files)) + "\n").encode()
    if receipt is not None:
        # A build can outlast an edit in the working copy. Only release the
        # exact files used to build the executable, with the reviewed inventory.
        with source_path.open("rb") as stream:
            data = stream.read((64 << 20) + 1)
        if len(data) > 64 << 20 or hashlib.sha256(data).hexdigest() != receipt["source_sha256"]:
            raise ValueError("Source ZIP differs from the build receipt.")
        return verified_archive(version, data, files[INVENTORY], receipt["inputs"])
    files["THIRD-PARTY-LICENCES.md"] = licences()
    files["BUILD-INFO.md"] = (
        f"# Llandow Editor {version}\n\n"
        f"Set `LLANDOW_EDITOR_VERSION` to `{version}`. For the portable Windows x64 editor, "
        "use Rust 1.100.1 with the MSVC toolchain, set `CARGO_PROFILE_RELEASE_DEBUG=0` and run "
        "`cargo build --locked --release -p le-app --bin llandoweditor`. "
        "See [Building](docs/BUILDING.md), [Licensing](LICENSING.md) and [Updates](docs/UPDATES.md).\n"
    ).encode()
    data = encode(version, files)
    return verified_archive(version, data, files[INVENTORY], build_inputs(files))


def encode(version, files):
    prefix = f"llandoweditor-{version}-source/"
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as z:
        for name, data in sorted(files.items()):
            info = zipfile.ZipInfo(prefix + name)
            info.external_attr = (0o100755 if name.startswith(".githooks/") or name.endswith(".sh") else 0o100644) << 16
            z.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)

    return buffer.getvalue()


def verified_archive(version, data, inventory, inputs):
    prefix = f"llandoweditor-{version}-source/"
    expected = set(inventory.decode().splitlines()) | {"THIRD-PARTY-LICENCES.md", "BUILD-INFO.md"}
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        if (len(z.infolist()) != len(expected) or set(z.namelist()) != {prefix + k for k in expected}
                or sum(i.file_size for i in z.infolist()) > 128 << 20):
            raise ValueError("Source archive verification failed.")
        delivered = {name: z.read(prefix + name) for name in expected}
    if delivered[INVENTORY] != inventory or build_inputs(delivered) != inputs or encode(version, delivered) != data:
        raise ValueError("Source archive does not match the checked build.")
    scan(delivered)
    return data


def build_portable(version, source):
    if sys.platform != "win32":
        raise ValueError("The Windows portable publisher needs the Windows x64 build tools.")
    target = ROOT / "target" / "public"
    target.mkdir(parents=True, exist_ok=True)
    # Cargo records these sources by their path under the target folder. A folder
    # left by an interrupted build would make its crates look current, and the
    # editor would be linked from their old code.
    for left in target.glob("open-*"):
        shutil.rmtree(left)
    # Never build from an adjacent private project or from a developer's
    # unreviewed working tree. Only the files in the inspected ZIP exist here.
    with tempfile.TemporaryDirectory(dir=target, prefix="open-") as temp:
        prefix = f"llandoweditor-{version}-source/"
        with zipfile.ZipFile(io.BytesIO(source)) as z:
            z.extractall(temp)
        folder = Path(temp) / prefix
        inputs = build_inputs({name: (folder / name).read_bytes()
                               for name in (folder / INVENTORY).read_text("utf8").splitlines()})
        env = {k: v for k, v in os.environ.items() if not k.upper().startswith(
            ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_PROFILE_", "RUSTC", "CARGO_BUILD_", "CARGO_TARGET_", "LLANDOW_"))}
        flags = (f"--remap-path-prefix={Path.home()}=build", f"--remap-path-prefix={ROOT}=LlandowEditor")
        env.update(LLANDOW_EDITOR_VERSION=version, LLANDOW_EDITOR_PACKAGE="portable",
                   CARGO_TARGET_DIR=str(target), CARGO_PROFILE_RELEASE_DEBUG="0", CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags))
        subprocess.run(["cargo", "build", "--locked", "--release", "-p", "le-app", "--bin", "llandoweditor"],
                       env=env, cwd=folder, check=True)
        exe = target / "release" / "llandoweditor.exe"
        data = exe.read_bytes()
        scan({"editor.exe": data})
        exe.with_suffix(".source.zip").write_bytes(source)
        receipt = dict(editor_sha256=hashlib.sha256(data).hexdigest(), version=version, inputs=inputs,
                       source_sha256=hashlib.sha256(source).hexdigest())
        exe.with_suffix(".build.json").write_text(json.dumps(receipt, sort_keys=True), encoding="utf8")
        print("Verified portable editor", receipt["editor_sha256"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version")
    parser.add_argument("--build", action="store_true", help="compile only the checked open Windows editor")
    parser.add_argument("--output", type=Path, help="local ZIP for inspection")
    args = parser.parse_args()
    if (args.build or args.output) and not args.version:
        parser.error("--build and --output require --version")
    try:
        if args.version:
            data = archive(args.version)
            if args.build:
                build_portable(args.version, data)
            if args.output:
                with args.output.open("xb") as stream:
                    stream.write(data)
            print("Verified source ZIP", hashlib.sha256(data).hexdigest())
        else:
            scan(snapshot())
            print("Verified public source and file inventory.")
    except ValueError as e:
        parser.error(str(e))
    except (OSError, subprocess.SubprocessError, zipfile.BadZipFile):
        parser.error("Could not collect or read all release files.")
