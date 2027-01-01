#!/usr/bin/env bash
# The public tree must stand on its own: nothing in it may link to, or name a
# file in, internal/ or extensions/ (neither is in the public repository). See
# check_links.py for the rules. The Cargo side of the same rule is checked by
# check-extension-boundary.sh.
# Run from anywhere: bash .github/scripts/check-private-boundary.sh
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
py="$(command -v python3 || command -v python)"
"$py" .github/scripts/check_links.py
