#!/usr/bin/env bash
# The open workspace must resolve and build independently of external
# providers. Detect dependencies on any package in an extensions/ folder.
# Checks that
#   1. no open package's dependency tree (normal, build and dev) lists a package
#      that lives under extensions/, and
#   2. no Cargo.toml outside extensions/ names extensions/ or one of its
#      packages, except the root workspace's `members` line.
# Run from anywhere: bash .github/scripts/check-extension-boundary.sh
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

# The packages under extensions/ (none since the split).
names=()
for manifest in extensions/*/Cargo.toml; do
    [ -f "$manifest" ] || continue
    [[ "${manifest#extensions/}" == extension-* ]] || { echo "FAIL: $manifest must be under extension-*"; exit 1; }
    name=$(sed -n 's/^name *= *"\(.*\)"/\1/p' "$manifest" | head -n1)
    [[ "${name}" == extension-* ]] || { echo "FAIL: $manifest package name must start with extension-"; exit 1; }
    names+=("$name")
done
# A native extension must use the extension- prefix, even outside this tree.
names+=('extension-[[:alnum:]_-]+')
pattern="extensions/|$(IFS='|'; echo "${names[*]}")"

failed=0

for pkg in le-units le-files le-core le-services le-ext le-ext-sdk le-app le-ui le-telemetry le-log-import le-ltn le-analyser le-command le-mcp; do
    tree=$(cargo tree --locked -p "$pkg" -e normal,build,dev --prefix none)
    for name in "${names[@]}"; do
        if grep -qE "^$name v" <<<"$tree"; then
            echo "FAIL: $pkg depends on $name"
            failed=1
        fi
    done
done

while IFS= read -r manifest; do
    hits=$(grep -nE "$pattern" "$manifest" | grep -vE '^[0-9]+:[[:space:]]*#' || true)
    if [ "$manifest" = "./Cargo.toml" ]; then
        hits=$(grep -vE '^[0-9]+:members = \[' <<<"$hits" || true)
    fi
    if [ -n "$hits" ]; then
        echo "FAIL: $manifest names something under extensions/:"
        echo "$hits"
        failed=1
    fi
done < <(find . -name Cargo.toml -not -path './extensions/*' -not -path '*/target/*' -not -path './.git/*')

if [ "$failed" -ne 0 ]; then
    exit 1
fi
echo "ok: nothing outside extensions/ depends on it"
