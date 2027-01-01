#!/usr/bin/env bash
# cargo clippy with warnings as errors, except the lints in
# .github/clippy-baseline.txt. Extra arguments go to cargo clippy, e.g.
#   .github/scripts/clippy.sh --features le-app/dev-tools
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
allow=()
while IFS= read -r line; do
    line="${line%%#*}"
    line="${line//[$'\t\r ']/}"
    [ -n "$line" ] && allow+=("-A" "$line")
done < "$here/clippy-baseline.txt"
cargo clippy --locked --workspace --all-targets "$@" -- -D warnings "${allow[@]}"
