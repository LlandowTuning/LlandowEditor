"""Run with python -B tools/test_publish_update.py."""
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import publish_update as pub
else:
    import publish_update as pub


class Publisher(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.updates = self.root / "updates"
        self.latest = self.updates / "latest.json"
        self.private = self.root / "test.key"
        self.pin = self.root / "pin"
        self.key = pub.Ed25519PrivateKey.from_private_bytes(b"t" * 32)
        self.enterContext(patch.object(pub.Ed25519PrivateKey, "generate", return_value=self.key))
        self.enterContext(patch.object(pub.getpass, "getpass", return_value="unit test"))
        self.archive = self.enterContext(patch.object(pub.release_source, "archive", return_value=b"reviewed source"))
        self.scan = self.enterContext(patch.object(pub, "scan"))
        self.call("init")
        self.call("empty")

    def call(self, *command):
        with contextlib.redirect_stdout(io.StringIO()):
            pub.main(["--key", str(self.private), "--public", str(self.pin), "--updates", str(self.updates),
                      *map(str, command)])

    def reject(self, *command):
        before = self.latest.read_bytes()
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
            self.call(*command)
        self.assertEqual(self.latest.read_bytes(), before)
        self.assertFalse((self.updates / ".publishing").exists())

    def feed(self):
        envelope = json.loads(self.latest.read_bytes())
        self.key.public_key().verify(bytes.fromhex(envelope["signature"]), envelope["payload"].encode())
        feed = json.loads(envelope["payload"])
        for item in feed["editors"] + feed["plugins"]:
            data = (self.updates / "files" / item["url"].removeprefix(pub.BASE)).read_bytes()
            self.assertEqual(len(data), item["size"])
            self.assertEqual(hashlib.sha256(data).hexdigest(), item["sha256"])
        return feed

    def exe(self, v, edition="open", arch="x86_64"):
        path = self.root / "test.exe"
        path.write_bytes(b"MZ" + bytes(58) + (64).to_bytes(4, "little") + b"PE\0\0\x64\x86"
                         + f"LlandowEditor-release:{v}:LlandowEditor-package:portable:".encode()
                         + self.pin.read_bytes().strip())
        path.with_suffix(".build.json").write_text(json.dumps({
            "version": v, "editor_sha256": hashlib.sha256(path.read_bytes()).hexdigest(), "inputs": {},
            "source_sha256": hashlib.sha256(b"reviewed source").hexdigest(),
        }))
        return ("editor", "--target", f"windows-{arch}", "--edition", edition, "--format", "exe", "--version", v, path)

    def test_keys_and_empty(self):
        self.assertEqual(self.feed(), {"schema": 1, "plugins": [], "editors": []})
        self.assertEqual(self.pin.read_text().strip(), pub.public_hex(self.key))
        self.assertNotIn(b"t" * 32, self.private.read_bytes())
        if os.name == "nt":
            self.assertTrue(self.private.read_bytes().startswith(pub.DPAPI))
        self.reject("init")
        self.reject("empty")
        self.pin.write_text("0" * 64)
        self.reject(*self.exe("1.2.3"))

    def test_passphrase_key(self):
        self.pin.unlink()
        self.private.unlink()
        self.call("init", "--pem")
        self.assertTrue(self.private.read_bytes().startswith(b"-----BEGIN ENCRYPTED PRIVATE KEY-----"))
        self.call(*self.exe("2.0.0"))
        self.assertEqual(self.feed()["editors"][0]["version"], "2.0.0")

    def test_newer_editor_only(self):
        self.call(*self.exe("1.9.0"))
        self.call(*self.exe("1.10.0"))
        self.reject(*self.exe("1.0.0", "other"))
        self.assertEqual([e["version"] for e in self.feed()["editors"]], ["1.10.0"])
        self.reject(*self.exe("1.10.0"))
        self.reject(*self.exe("1.9.0"))
        self.reject("plugin", "external-package")
        self.assertEqual(self.feed()["plugins"], [])

    def test_catalogue_only_is_explicit_and_scoped_to_the_release(self):
        self.reject(*self.exe("1.0.0", "other"), "--catalogue-only")
        self.call(*self.exe("1.0.0"), "--catalogue-only")
        self.assertIs(self.feed()["editors"][0]["catalogue_only"], True)
        self.call(*self.exe("1.0.1"))
        self.assertNotIn("catalogue_only", self.feed()["editors"][0])

    def test_wrong_input(self):
        self.reject(*self.exe("1.0.0", arch="aarch64"))
        for v in ("01.0.0", "1.2", "1.2.3-rc.1", "1.x.3"):
            self.reject(*self.exe(v))
        command = self.exe("1.0.0")
        self.exe("1.0.1")
        self.reject(*command)
        with patch.object(pub, "EDITOR_LIMIT", 10):
            self.reject(*command)
        with patch.object(pub, "MANIFEST_LIMIT", len(self.latest.read_bytes())):
            self.reject(*self.exe("1.0.0"))
        self.assertFalse((self.updates / "files").exists())

    def test_other_targets(self):
        elf = b"\x7fELF\x02\x01\0\0"
        marker = b"LlandowEditor-release:2.0.1:LlandowEditor-package:portable:" + self.pin.read_bytes().strip()
        for target, fmt, raw in [
            ("linux-aarch64", "bin", elf + bytes(10) + b"\xb7\0" + marker),
            ("linux-x86_64", "appimage", elf + b"AI\x02" + bytes(7) + b"\x3e\0"),
            ("macos-aarch64", "bin", b"\xcf\xfa\xed\xfe\x0c\0\0\x01" + marker),
            ("macos-x86_64", "dmg", b"koly" + bytes(508)),
        ]:
            path = self.root / ("test." + fmt)
            path.write_bytes(raw)
            self.call("editor", "--target", target, "--edition", "open", "--format", fmt, "--version", "2.0.1", path)
        self.assertEqual(len(self.feed()["editors"]), 4)

    def test_portable_editor_needs_the_same_trust_key(self):
        command = self.exe("1.0.0")
        path = command[-1]
        path.write_bytes(path.read_bytes().replace(self.pin.read_bytes().strip(), b"f" * 64))
        self.reject(*command)

    def test_non_portable_binary_and_fake_msi(self):
        command = self.exe("1.0.0")
        path = command[-1]
        path.write_bytes(path.read_bytes().replace(b":portable:", b":msi:"))
        self.reject(*command)
        path.write_bytes(bytes.fromhex("d0cf11e0a1b11ae1"))
        self.reject("editor", "--target", "windows-x86_64", "--edition", "open", "--format", "msi",
                    "--version", "1.0.0", path)

    @unittest.skipUnless(os.name == "nt", "requires Windows Installer")
    def test_windows_installer_product_version(self):
        from win32com.client.dynamic import Dispatch
        path = self.root / "test.msi"
        # A temporary MSI database containing just the Property table.
        db = Dispatch("WindowsInstaller.Installer").OpenDatabase(str(path), 3)
        db.OpenView("CREATE TABLE `Property` (`Property` CHAR(72) NOT NULL, "
                    "`Value` CHAR(0) NOT NULL LOCALIZABLE PRIMARY KEY `Property`)").Execute()
        db.OpenView("INSERT INTO `Property` (`Property`, `Value`) VALUES ('ProductVersion', '2.0.1')").Execute()
        db.Commit()
        del db
        original = path.read_bytes()
        command = ("editor", "--target", "windows-x86_64", "--edition", "open", "--format", "msi", "--version")
        self.reject(*command, "2.0.2", path)
        self.call(*command, "2.0.1", path)
        self.assertEqual(self.feed()["editors"][0]["version"], "2.0.1")
        self.assertEqual(original, path.read_bytes())

    def test_bad_transfer_never_switches_manifest(self):
        with patch.object(pub.shutil, "copyfileobj", side_effect=lambda _, stream: stream.write(b"truncated")):
            self.reject(*self.exe("1.0.0"))
        self.assertEqual(list((self.updates / "files").iterdir()), [])

    def test_findings_block_all_uploads(self):
        self.archive.side_effect = ValueError("Blocked source")
        self.reject(*self.exe("1.0.0"))
        self.scan.side_effect = ValueError("Blocked binary")
        self.reject(*self.exe("1.0.0"))
        self.assertFalse((self.updates / "files").exists())
        self.assertFalse((self.root / "downloads").exists())

    def test_exact_build_and_signed_source(self):
        cmd = self.exe("1.2.3")
        self.call("--check-only", *cmd)
        self.assertEqual(self.feed()["editors"], [])
        self.assertFalse((self.root / "downloads").exists())
        cmd[-1].write_bytes(cmd[-1].read_bytes() + b"changed")
        self.reject(*cmd)
        self.call(*self.exe("1.2.3"))
        entry = self.feed()["editors"][0]
        self.assertNotIn("companion", entry)
        self.assertEqual(entry["source_sha256"], hashlib.sha256(self.archive.return_value).hexdigest())
        self.assertTrue((self.root / "downloads" / "llandoweditor-1.2.3-source.zip").is_file())

    def test_bad_signature_and_wrong_existing_file(self):
        command = self.exe("1.0.0")
        files = self.updates / "files"
        files.mkdir()
        (files / (hashlib.sha256(command[-1].read_bytes()).hexdigest() + ".exe")).write_bytes(b"wrong")
        self.reject(*command)
        self.latest.write_bytes(self.latest.read_bytes().replace(b"schema", b"schema2"))
        self.reject(*self.exe("1.0.0"))


class SourceArchive(unittest.TestCase):
    def test_only_exact_checked_files_are_accepted(self):
        source = pub.release_source
        inventory = b"Cargo.toml\ntools/source-files.txt\n"
        files = {source.INVENTORY: inventory, "Cargo.toml": b"package", "BUILD-INFO.md": b"build",
                 "THIRD-PARTY-LICENCES.md": b"terms"}
        inputs = source.build_inputs(files)
        data = source.encode("1.2.3", files)
        with patch.object(source, "scan") as scan:
            self.assertEqual(source.verified_archive("1.2.3", data, inventory, inputs), data)
            scan.assert_called_once_with(files)
        for bad in (data + b"extra", source.encode("1.2.4", files),
                    source.encode("1.2.3", {**files, "Cargo.toml": b"changed"}),
                    source.encode("1.2.3", {**files, "example/plugin.toml": b"extra"})):
            with self.assertRaises(ValueError):
                source.verified_archive("1.2.3", bad, inventory, inputs)


if __name__ == "__main__":
    unittest.main()
