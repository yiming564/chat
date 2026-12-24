#!/usr/bin/env python3
"""Exercise the release gate with tiny synthetic executable headers, never real credentials."""
from pathlib import Path
from unittest import TestCase, main
from unittest.mock import patch
import contextlib
import io
import json
import re
import shutil
import struct
import sys
import tarfile
import tempfile
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import package
import release


def fixture(platform):
    if platform.startswith("linux"):
        cpu = 62 if platform.endswith("x86_64") else 183
        return b"\x7fELF\x02\x01" + bytes(12) + struct.pack("<H", cpu)
    if platform.startswith("macos"):
        cpu = 7 if platform.endswith("x86_64") else 12
        return b"\xcf\xfa\xed\xfe" + struct.pack("<I", 0x1000000 + cpu)
    return b"MZ" + bytes(58) + struct.pack("<I", 64) + b"PE\0\0\x64\x86"


def archive(root, platform, program, header=None):
    folder, filename, binary = package.names(program, platform)
    contents = {name: b"text" for name in ("README.md", "README.zh-CN.md", "LICENSE", "THIRD-PARTY.txt")}
    if program == "chat":
        contents["SYNTAX-NOTICES.md"] = b"text"
    contents[binary] = header or fixture(platform)
    path = root / filename
    if filename.endswith(".zip"):
        with zipfile.ZipFile(path, "w") as z:
            for name, data in contents.items():
                z.writestr(f"{folder}/{name}", data)
    else:
        with tarfile.open(path, "w:gz") as tar:
            for name, data in contents.items():
                member = tarfile.TarInfo(f"{folder}/{name}")
                member.mode = 0o755 if name == binary else 0o644
                member.size = len(data)
                tar.addfile(member, io.BytesIO(data))
    return path


class ReleaseChecks(TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for platform in package.TARGETS:
            for program in package.PROGRAMS:
                archive(self.root, platform, program)

    def test_matrix_matches_release_targets(self):
        expected = {"linux-x86_64", "linux-aarch64", "macos-aarch64", "windows-x86_64"}
        workflow = (package.ROOT / ".github/workflows/ci.yml").read_text("utf-8")
        platforms = re.findall(r"^ +- platform: ([\w-]+)$", workflow, re.MULTILINE)
        self.assertCountEqual(platforms, expected)
        self.assertEqual(set(package.TARGETS), expected)
        archive(self.root, "macos-x86_64", "chat")
        with self.assertRaisesRegex(ValueError, "Unexpected"):
            package.check(self.root)

    def test_incomplete_or_mismatched_archives(self):
        package.check(self.root)
        manifest = self.root / "SHA256SUMS"
        self.assertEqual(len(manifest.read_text().splitlines()), 8)
        package.check(self.root)
        manifest.write_text("corrupt")
        with self.assertRaisesRegex(ValueError, "checksums"):
            package.check(self.root)
        path = archive(self.root, "macos-aarch64", "chat", fixture("macos-x86_64"))
        with self.assertRaisesRegex(ValueError, "architecture"):
            package.check(self.root)
        path.unlink()
        with self.assertRaisesRegex(ValueError, "missing"):
            package.check(self.root)

    def test_preview_or_publish_only_after_download_verification(self):
        sha = "d" * 64
        events = []
        draft = True
        corrupt = True

        def simulate(tool, cmd, *args, **kwargs):
            nonlocal draft
            if tool == "git":
                self.assertEqual(cmd, "rev-parse")
                return sha
            self.assertEqual((tool, cmd), ("gh", "release"))
            action = args[0]
            events.append(action)
            if action == "list":
                return "[]"
            if action == "view":
                assets = [{"name": p.name, "size": p.stat().st_size} for p in self.root.iterdir()]
                return json.dumps(dict(isDraft=draft, assets=assets, url="local release"))
            if action == "download":
                path = args[args.index("--dir") + 1]
                shutil.copytree(self.root, path)
                if corrupt:
                    (path / "SHA256SUMS").write_bytes(b"damaged")
            if action == "edit" and "--draft=false" in args:
                draft = False
            return ""

        env = dict(GITHUB_REPOSITORY=release.REPO, GITHUB_EVENT_NAME="push",
                   GITHUB_REF="refs/heads/main", GITHUB_SHA=sha)
        with patch.dict("os.environ", env, clear=True), patch.object(release, "run", simulate):
            with self.assertRaisesRegex(ValueError, "Upload mismatch"):
                release.publish(self.root)
            self.assertTrue(draft)
            corrupt = False
            events.clear()
            release.publish(self.root)
            self.assertEqual(events, ["list", "create", "upload", "view", "download", "edit", "view"])
            self.assertFalse(draft)
            with patch.dict("os.environ", GITHUB_SHA="different"):
                with self.assertRaisesRegex(ValueError, "tag"):
                    release.publish(self.root)


if __name__ == "__main__":
    with contextlib.redirect_stdout(io.StringIO()):
        main()
