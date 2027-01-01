"""Exercise hooks against temporary Git objects without contacting a remote."""
import contextlib
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from . import check_public as public


class GitChecks(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(tempfile.TemporaryDirectory())
        self.enterContext(contextlib.chdir(directory))
        # Hooks may be launched from another repository with an alternate index.
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        env.update(GIT_AUTHOR_NAME="Tester", GIT_AUTHOR_EMAIL="tester@example.com",
                   GIT_COMMITTER_NAME="Tester", GIT_COMMITTER_EMAIL="tester@example.com",
                   GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
        self.enterContext(patch.dict(os.environ, env, clear=True))
        self.git("init", "-q")
        self.checked = []
        self.enterContext(patch.object(public, "scan", side_effect=lambda files: self.checked.append(files)))

    @staticmethod
    def git(*args, data=b""):
        return subprocess.run(["git", *args], input=data, check=True, capture_output=True).stdout.strip().decode()

    def fixture(self, body, message, parent=None):
        Path("sample.rs").write_bytes(body)
        self.git("add", "sample.rs")
        tree = self.git("write-tree")
        parents = ["-p", parent] if parent else []
        return self.git("commit-tree", tree, *parents, data=message)

    def test_staged_reads_exact_index_including_renames(self):
        self.fixture(b"index", b"fixture")
        self.git("mv", "sample.rs", "two words.rs")
        Path("two words.rs").write_bytes(b"worktree")
        self.git("update-index", "--add", "--cacheinfo", "100644",
                 self.git("hash-object", "-w", "--stdin", data=b"other"), "more.txt")
        public.check(public.snapshot(None, set()), "Staged")
        self.assertEqual(self.checked, [{"two words.rs": b"index", "more.txt": b"other"}])

    def test_every_outgoing_tree_and_message_including_an_intermediate_change(self):
        base = self.fixture(b"base", b"base")
        first = self.fixture(b"intermediate", b"first", base)
        last = self.fixture(b"final", b"last", first)
        refs = [f"refs/heads/main {last} refs/heads/main {base}\n".encode()]
        public.outgoing(public.push_refs(refs))
        self.assertCountEqual([v for f in self.checked for k, v in f.items() if k.endswith("/source/sample.rs")],
                              [b"final", b"intermediate"])
        messages = [v.strip() for f in self.checked for k, v in f.items() if k.endswith("/commit-message.txt")]
        self.assertCountEqual(messages, [b"first", b"last"])

    def test_inventory_must_match_the_index_even_after_worktree_fix(self):
        self.fixture(b"index", b"fixture")
        inventory = Path(public.INVENTORY)
        inventory.parent.mkdir()
        inventory.write_text(public.INVENTORY + "\n", encoding="utf8")
        self.git("add", public.INVENTORY)
        inventory.write_text("sample.rs\n" + public.INVENTORY + "\n", encoding="utf8")
        with self.assertRaisesRegex(public.Blocked, "Staged paths differ"):
            public.check_index()
        self.assertEqual(self.checked, [])
        self.git("add", public.INVENTORY)
        public.check_index()
        self.assertEqual(len(self.checked), 1)

    def test_new_ref_checks_annotation_and_ancestor_failure_stops_push(self):
        base = self.fixture(b"earlier", b"initial")
        tip = self.fixture(b"clean", b"current", base)
        self.git("tag", "-a", "v1", "-m", "annotation", tip)
        tag = self.git("rev-parse", "refs/tags/v1")

        def reject_earlier(files):
            self.checked.append(files)
            if b"earlier" in files.values():
                raise ValueError("test rule")

        with patch.object(public, "scan", side_effect=reject_earlier), self.assertRaises(public.Blocked) as caught:
            public.outgoing([(tag, "0" * len(tag))])
        self.assertIn("test rule", str(caught.exception))
        self.assertNotIn("earlier", str(caught.exception))
        self.assertTrue(any(b"annotation" in f.get(f"{tag}/tag-message.txt", b"") for f in self.checked))

    def test_deletion_skips_objects_and_bad_id_is_blocked(self):
        public.outgoing([("0" * 40, "1" * 40)])
        self.assertEqual(self.checked, [])
        with self.assertRaises(public.Blocked):
            list(public.push_refs([b"refs/heads/main --all refs/heads/main 1"]))

    def test_staged_link_is_blocked(self):
        obj = self.git("hash-object", "-w", "--stdin", data=b"destination")
        self.git("update-index", "--add", "--cacheinfo", "120000", obj, "link")
        with self.assertRaises(public.Blocked):
            public.snapshot(None, set())
