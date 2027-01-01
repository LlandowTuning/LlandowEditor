# Contributing

Thank you for helping with LlandowEditor.

## Check public source

Enable the repository hooks once per clone with Python 3.11 or later.

```sh
git config --local core.hooksPath .githooks
python -I -B tools/check_public.py --staged
```

The commit hook checks the complete Git index. When adding, deleting or
renaming files, review and stage the matching changes to the sorted
[`tools/source-files.txt`](tools/source-files.txt) inventory. The first
check downloads a pinned scanner and verifies its checksum. Scans run locally.

The push hook checks the contents and messages of every
outgoing commit and annotated tag. A new branch has no previous remote tip,
so its full history is checked. Fetch any missing history before retrying.
Fix the flagged commit before pushing, including any earlier commit that
introduced material removed in a later revision.

Run `python -I -B tools/check_public.py` to check the current commit.
The build and packaging workflows run these checks before compiling.

## Terms for contributions

LlandowEditor is released under the AGPL-3.0 (see [LICENSING.md](LICENSING.md)).
Every contribution is accepted on these terms:

1. You license your contribution to everyone under the licence of the part of
   the project it goes into: the AGPL-3.0 with the plugin exception in
   [PLUGIN-EXCEPTION.md](PLUGIN-EXCEPTION.md) for the editor, and the MIT
   License for `crates/le-ext-sdk`.
2. You also grant Llandow Tuning a perpetual, worldwide, non-exclusive,
   royalty-free, irrevocable licence to use, modify, distribute and sublicense
   your contribution under other licence terms, including in its own closed
   extensions and products. This does not take away any right you have in your
   own work.
3. You confirm that the contribution is your own work, or that you have the
   right to submit it on these terms, and that it contains no code taken from
   software whose licence forbids this (including other tuning tools'
   decompiled or leaked code).

Opening a pull request means you agree to these terms. Add this line to each
commit to record it:

    Signed-off-by: Your Name <you@example.com>

(`git commit -s` adds it for you.)

## Names

Keep the "Based on LlandowEditor by Llandow Tuning" notice and the copyright
notices where they are; see [NAME-AND-ATTRIBUTION.md](NAME-AND-ATTRIBUTION.md).
