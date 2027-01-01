#!/usr/bin/env bash
# Source and prose files use LF line endings. Fails when a tracked file of
# those types contains a carriage return. Git never converts line endings here
# (`* -text` in .gitattributes), so this check is what keeps them LF.
# Run from anywhere: bash .github/scripts/check-line-endings.sh
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

# The files that must be LF.
checked=(
    '*.rs' '*.toml' '*.lock' '*.md' '*.py' '*.sh' '*.yml' '*.yaml' '*.txt'
    '.gitignore' '*.gitattributes' '.editorconfig' '.git-blame-ignore-revs' '.githooks/*' 'LICENSE' '*/LICENSE'
)
# Left as they are: test and example data whose bytes are the point, and
# Windows scripts that need CRLF.
excluded=(
    '**/fixtures/**' '**/testdata/**' 'spec/*/examples/**'
    '**/*.bat' '**/*.cmd' '**/*.ps1'
)

pathspec=()
for p in "${excluded[@]}"; do
    pathspec+=(":(exclude,glob)$p")
done

# Working tree copies of tracked files. -I skips binary files; -U stops Git
# for Windows' grep from dropping the CR before it looks.
cr=$'\r'
hits=$(git ls-files -z -- "${checked[@]}" "${pathspec[@]}" | xargs -0 grep -lIU "$cr" || true)
if [ -n "$hits" ]; then
    echo "FAIL: these files contain CR (convert them to LF line endings):"
    echo "$hits"
    exit 1
fi
echo "ok: source files use LF line endings"
