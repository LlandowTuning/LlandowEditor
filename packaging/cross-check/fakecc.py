"""Check-only stand-in for a C cross compiler and archiver.

`cargo check --target <other OS>` runs build scripts, and `ring` (TLS, through
ureq and rustls) compiles C and assembly in its build script. Without a C cross
toolchain that fails, although `cargo check` never links anything. This script
answers the compiler's and archiver's calls with empty outputs so the Rust code
can be type-checked for Linux and macOS from Windows. Nothing it produces can
be linked: real builds for each OS happen in CI (see docs/BUILDING.md).

Used through cross-check.sh, which points CC_<target> and AR_<target> at it.
"""

import sys


def compiler(args):
    if "-E" in args:
        # Compiler family detection preprocesses a probe file: say "GNU".
        sys.stdout.write("gnu\n")
        return 0
    for i, a in enumerate(args):
        if a == "-o" and i + 1 < len(args):
            open(args[i + 1], "wb").close()
        elif a.startswith("-o") and len(a) > 2:
            open(a[2:], "wb").close()
    return 0


def archiver(args):
    for a in args:
        if a.endswith(".a"):
            with open(a, "wb") as f:
                f.write(b"!<arch>\n")
            break
    return 0


if __name__ == "__main__":
    role, rest = sys.argv[1], sys.argv[2:]
    sys.exit(archiver(rest) if role == "ar" else compiler(rest))
