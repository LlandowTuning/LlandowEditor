"""Check release bytes locally. Python 3.11+ and a pinned Gitleaks executable."""
import hashlib
import io
import json
import os
import struct
from pathlib import Path
import platform
import re
import subprocess
import tarfile
import tempfile
import urllib.request
import zipfile

# From gitleaks_8.30.1_checksums.txt at https://github.com/gitleaks/gitleaks/releases/tag/v8.30.1
VERSION = "8.30.1"
CHECKSUMS = {
    "windows_x64.zip": "d29144deff3a68aa93ced33dddf84b7fdc26070add4aa0f4513094c8332afc4e",
    "windows_arm64.zip": "b95f5e4f5c425cedca7ee203d9afd29597e692c4924a12ed42f970537c72cc0f",
    "darwin_x64.tar.gz": "dfe101a4db2255fc85120ac7f3d25e4342c3c20cf749f2c20a18081af1952709",
    "darwin_arm64.tar.gz": "b40ab0ae55c505963e365f271a8d3846efbc170aa17f2607f13df610a9aeb6a5",
    "linux_x64.tar.gz": "551f6fc83ea457d62a0d98237cbad105af8d557003051f41f3e7ca7b3f2470eb",
    "linux_arm64.tar.gz": "e4a487ee7ccd7d3a7f7ec08657610aa3606637dab924210b3aee62570fb4b080",
}


def _tool(folder):
    system = platform.system().lower()
    arch = platform.machine().lower()
    arch = {"amd64": "x64", "x86_64": "x64", "aarch64": "arm64"}.get(arch, arch)
    windows = system == "windows"
    asset = system + "_" + arch + (".zip" if windows else ".tar.gz")
    expected = CHECKSUMS[asset]
    name = f"gitleaks_{VERSION}_{asset}"
    root = Path(os.getenv("LOCALAPPDATA") or os.getenv("XDG_CACHE_HOME") or Path.home() / ".cache")
    cache = root / "LlandowEditorRelease" / "cache"
    cache.mkdir(parents=True, exist_ok=True, mode=0o700)
    path = cache / name
    if not path.exists():
        url = f"https://github.com/gitleaks/gitleaks/releases/download/v{VERSION}/{name}"
        with urllib.request.urlopen(url, timeout=25) as response:
            data = response.read(32 << 20)
        if hashlib.sha256(data).hexdigest() != expected:
            raise ValueError("Invalid scanner download.")
        with tempfile.NamedTemporaryFile(dir=cache, delete=False) as tmp:
            tmp.write(data)
        try:
            os.replace(tmp.name, path)
        finally:
            Path(tmp.name).unlink(missing_ok=True)
    # Verify the exact bytes to be extracted on every use, including cache hits.
    with path.open("rb") as handle:
        data = handle.read((32 << 20) + 1)
    if hashlib.sha256(data).hexdigest() != expected:
        raise ValueError("Cached scanner checksum mismatch.")
    tool = folder / ("gitleaks.exe" if windows else "gitleaks")
    if windows:
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            tool.write_bytes(archive.read(tool.name))
    else:
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
            tool.write_bytes(archive.extractfile(tool.name).read())
        tool.chmod(0o700)
    return tool


# Keep literal private names and test secrets out of the public tree.
SENSITIVE_PATH = re.compile(
    r"(^|/)(?:\.env(?:[.-][^/]*)?|\.netrc|\.npmrc|\.pypirc|\.git-credentials|id_(?:rsa|dsa|ecdsa|ed25519)"
    r"|credentials(?:\..+)?|secrets?\.(?:json|toml|ya?ml)|.*\.(?:pfx|p12|pem|key|jks|kdbx|ppk))$"
)
RULES = {
    "private-host": re.compile(
        rb"\beffor" rb"dev\b|\b(?:web[1-3]|dev[2]|fs[1]|core[4]|test" rb"dev|ecuengine[1])\b"
        rb"|(?:https?://|\\\\)[a-z0-9.-]+\.(?:corp|lan|internal|local)\b"
    ),
    "private-path": re.compile(
        rb"(?:[a-z]:[\\/]+(?:main" rb"projects|users|code[x]home|inetpub|sites)[\\/]+"
        rb"|/(?:users|home)/[a-z0-9_.-]+/|\\\\[a-z0-9.-]+\\[a-z0-9_-]+\$\\)"
    ),
    "private-key": re.compile(rb"-----begin (?:[a-z0-9 ]+ )?private key-----[\r\n]+[a-z0-9+/=]{12,}"),
    "credential": re.compile(
        rb"""\b(?:password|passwd|pwd|passphrase|secret|client[_-]?secret|access[_-]?token|api[_-]?key|auth[_-]?token|signing[_-]?key)"""
        rb"""["']?[ \t]*[:=][ \t]*(?:(?:b|r)?["'][^"'\r\n{}$]{6,}["']|[a-z0-9_./+=-]{8,}[ \t]*(?:;|$))"""
        rb"""|\b(?:https?|ftp|postgres(?:ql)?|mysql|mongodb(?:\+srv)?)://[^/\s:@]+:[^/\s@]+@"""
        rb"""|\b(?:authorization[ \t]*:[ \t]*)?bearer[ \t]+[a-z0-9_.+/=-]{12,}""", re.M
    ),
    "ai-attribution": re.compile(
        rb"\b(?:co-authored-by|generated|written|created|assisted|authored|powered|produced|suggested|edited)"
        rb"(?:\s+(?:by|using|with))?[\s:*-]+(?:an?\s+)?(?:ai\b|llm\b|gpt[- ]?\d|code[x]\b|c[l]aude\b|copi[l]ot\b)"
        rb"|\b(?:open" rb"ai|chat" rb"gpt|anthro" rb"pic|c[l]aude|copi[l]ot|code[x]|gem" rb"ini|gpt-\d+)\b"
        rb"|(?:^|\s)(?://[/!]?|#|/\*|<!--)\s*(?:ai|llm)\s*(?::|generated|assistant|note|suggestion)", re.M
    ),
}
PROVIDER = re.compile(
    rb"llandow[-_.]?tun" rb"ing|llandoweditor[-_]tuning|llandow[-_]auth|llandow tuning[ \t]+(?:maps|extension|plugin|account|service)"
    rb"|lt[-_]?local" rb"maps|lt[-_]?dyn" rb"o|(?:^|[-_./\s])(?:amd[1]|pmd[1])\b"
    rb"|\ble[-]auth\b|tuning\.wales/api/lteditor[-]desktop(?!/v1/public/ops)"
)
PUBLIC_REPO = rb"https://github\.com/llandow" rb"tuning/(?:ltn-protocol|llandoweditor)(?:\.git)?"
PUBLIC_URL = re.compile(PUBLIC_REPO + rb"(?=[^a-z0-9_-]|$)")
LEGACY = b"lt" b"dyno-links.json"


def _inspect(path, data, private, binary=False):
    data = data.lower()
    if not private:
        # Rust stores adjacent strings without delimiters in a release binary.
        if binary:
            data = re.sub(PUBLIC_REPO, b"", data).replace(LEGACY, b"")
        else:
            data = PUBLIC_URL.sub(b"", data).replace(b'"' + LEGACY + b'"', b"")
        if match := PROVIDER.search(data):
            yield path, 1 if binary else data.count(b"\n", 0, match.start()) + 1, "private-provider"
    for rule, rx in RULES.items():
        if match := rx.search(data):
            yield path, 1 if binary else data.count(b"\n", 0, match.start()) + 1, rule


def _rust_segments(data):
    """Keep every byte, splitting strings only at confirmed Rust location records."""
    # A non-terminated panic message may abut an aligned Location whose
    # filename address starts with a printable byte. Verify both the address
    # and its filename in the same PE section before separating those inputs.
    pe = int.from_bytes(data[60:64], "little")
    if (data[:2] != b"MZ" or pe < 64 or data[pe:pe+6] != b"PE\0\0\x64\x86"
            or data[pe+24:pe+26] != b"\x0b\x02"):
        return (data,)
    image = struct.unpack_from("<Q", data, pe + 48)[0]
    first = pe + 24 + struct.unpack_from("<H", data, pe + 20)[0]
    cuts = [0]
    for i in range(struct.unpack_from("<H", data, pe + 6)[0]):
        section = first + 40 * i
        if data[section:section + 8] != b".rdata\0\0":
            continue
        rva, size, offset = struct.unpack_from("<III", data, section + 12)
        if offset + size > len(data):
            raise ValueError("Invalid read-only data section.")
        for m in re.finditer(rb"internal error: entered unreachable code", data[offset:offset+size]):
            loc = offset + m.end()
            if loc % 8 or loc + 24 > offset + size:
                continue
            address, length, line, column = struct.unpack_from("<QQII", data, loc)
            start = address - image - rva + offset
            if (offset <= start and 4 <= length <= 1024 and start + length <= offset + size
                    and line and column and data[start:start+length].endswith(b".rs")):
                cuts.append(loc)
    cuts.append(len(data))
    return (data[a:b] for a, b in zip(cuts, cuts[1:]))


def _strings(data):
    # Gitleaks skips binary files. Supply printable runs, including UTF-16 resources.
    for regex in (rb"[\x20-\x7e]{5,}", rb"(?:[\x20-\x7e]\x00){5,}"):
        for match in re.finditer(regex, data):
            yield match.group().replace(b"\0", b"") + b"\n"


def _gitleaks(folder, paths):
    # Anonymous names, clean working directory, built-in rules. Ignore host
    # configuration and in-source directives. Never print scanner output.
    env = {k: v for k, v in os.environ.items() if k.upper() in {"SYSTEMROOT", "TEMP", "TMP", "TMPDIR"}}
    result = subprocess.run(
        [str(_tool(folder)), "dir", "--no-banner", "--no-color", "--redact=100", "--ignore-gitleaks-allow",
         "--report-format=json", "--report-path=-", "--exit-code=29", "input"],
        cwd=folder, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=180, check=False,
    )
    if result.returncode not in (0, 29):
        raise ValueError("Scanner failed.")
    report = json.loads(result.stdout)
    if not isinstance(report, list) or bool(report) != (result.returncode == 29):
        raise ValueError("Invalid scanner result.")
    for item in report:
        path, binary = paths[Path(item["File"]).name]
        rule = item["RuleID"]
        if not re.fullmatch(r"[a-zA-Z0-9_.-]+", rule):
            raise ValueError("Invalid scanner result.")
        yield path, 1 if binary else int(item["StartLine"]), "gitleaks/" + rule


def scan(files: dict[str, bytes], *, private_binary=False) -> None:
    """Check a snapshot locally. ValueError contains only paths, lines and rules."""
    findings = set()
    if not files:
        return
    try:
        with tempfile.TemporaryDirectory(prefix="editor-scan-") as tmp:
            folder = Path(tmp)
            inputs = folder / "input"
            inputs.mkdir()
            paths = {}
            for n, (name, data) in enumerate(files.items()):
                if re.search(r"[:\\\x00-\x1f\x7f]", name) or any(p in {"", ".", ".."} for p in name.split("/")):
                    raise ValueError("Invalid input path.")
                if SENSITIVE_PATH.search(name.lower()):
                    findings.add((name, 1, "private-file"))
                findings.update(_inspect(name, name.encode(), private_binary))
                binary = b"\0" in data[:8192] or name.lower().endswith((".exe", ".dll", ".msi", ".dmg", ".appimage", ".wasm"))
                filename = f"{n}.txt"
                paths[filename] = name, binary
                if binary:
                    data = b"".join(text for block in _rust_segments(data) for text in _strings(block))
                findings.update(_inspect(name, data, private_binary, binary))
                (inputs / filename).write_bytes(data)
            findings.update(_gitleaks(folder, paths))
    except Exception:
        raise ValueError("Release scanner unavailable or invalid input. Publication blocked.") from None
    if findings:
        raise ValueError("\n".join(f"{path}:{line}: {rule}" for path, line, rule in sorted(findings)))

