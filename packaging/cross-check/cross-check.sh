#!/usr/bin/env bash
# Type-check the workspace for Linux and macOS from any host, without a C
# cross toolchain. See fakecc.py for why this is check-only.
#
#   packaging/cross-check/cross-check.sh                 # both targets
#   packaging/cross-check/cross-check.sh aarch64-apple-darwin
#
# Needs: rustup targets x86_64-unknown-linux-gnu and aarch64-apple-darwin, and
# python (or python3) on PATH.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
targets=("$@")
if [ ${#targets[@]} -eq 0 ]; then
    targets=(x86_64-unknown-linux-gnu aarch64-apple-darwin)
fi

py="$(command -v python3 || command -v python)"
work="${CARGO_TARGET_DIR:-$here/../../target}/cross-check-tools"
mkdir -p "$work"

case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*)
        # cc-rs starts the compiler with CreateProcess: give it a .cmd file.
        winpy="$(cygpath -w "$py")"
        winscript="$(cygpath -w "$here/fakecc.py")"
        printf '@"%s" "%s" cc %%*\r\n' "$winpy" "$winscript" > "$work/fakecc.cmd"
        printf '@"%s" "%s" ar %%*\r\n' "$winpy" "$winscript" > "$work/fakear.cmd"
        cc_tool="$(cygpath -w "$work/fakecc.cmd")"
        ar_tool="$(cygpath -w "$work/fakear.cmd")"
        ;;
    *)
        printf '#!/bin/sh\nexec "%s" "%s" cc "$@"\n' "$py" "$here/fakecc.py" > "$work/fakecc"
        printf '#!/bin/sh\nexec "%s" "%s" ar "$@"\n' "$py" "$here/fakecc.py" > "$work/fakear"
        chmod +x "$work/fakecc" "$work/fakear"
        cc_tool="$work/fakecc"
        ar_tool="$work/fakear"
        ;;
esac

for t in "${targets[@]}"; do
    var="${t//-/_}"
    echo "== cargo check --target $t"
    env "CC_$var=$cc_tool" "AR_$var=$ar_tool" \
        cargo check --locked --workspace --all-targets --target "$t"
    env "CC_$var=$cc_tool" "AR_$var=$ar_tool" \
        cargo check --locked --workspace --all-targets --features le-app/dev-tools --target "$t"
done
