#!/usr/bin/env python3
"""Stage native binaries and publish only after all uploaded bytes have been verified."""
from argparse import ArgumentParser
from hashlib import sha256
from pathlib import Path
import json
import os
import tempfile

from package import ROOT, VERSION, check, require, run

REPO = "yiming564/chat"
TAG = f"v{VERSION}"


def notes():
    def changes(filename):
        text = (ROOT / filename).read_text("utf-8")
        _, found, items = text.partition(f"\n## {VERSION} - ")
        require(found, f"{filename} has no {TAG} section")
        return items.partition("\n")[2].split("\n## ", 1)[0].strip()

    link = f"https://github.com/{REPO}/blob/{TAG}/docs"
    return f"""## English

[Download and verify]({link}/install.md) · [Client guide]({link}/client.md) · [Server setup]({link}/deploy.md)

Choose `chat` for the terminal client or `chatd` for the relay. Each has Windows x64, macOS Intel and Apple silicon, and Linux x64 and ARM64 packages. Check the archive against `SHA256SUMS`. Windows binaries have no Authenticode signature. macOS binaries have no Developer ID signature or notarization.

**Experimental and unaudited.** Use non-sensitive test data.

{changes("CHANGELOG.md")}

## 简体中文

[下载与校验]({link}/zh-CN/install.md) · [客户端指南]({link}/zh-CN/client.md) · [服务端部署]({link}/zh-CN/deploy.md)

终端客户端选 `chat`，服务端选 `chatd`。两者分别提供 Windows x64、macOS Intel 和 Apple 芯片、Linux x64 和 ARM64 程序包。请对照 `SHA256SUMS` 校验。Windows 版本没有 Authenticode 签名，macOS 版本没有 Developer ID 签名和公证。

**实验版本，未经审计。** 请使用非敏感测试数据。

{changes("CHANGELOG.zh-CN.md")}
"""


def publish(directory):
    require(os.getenv("GITHUB_REPOSITORY") == REPO and os.getenv("GITHUB_EVENT_NAME") == "push"
            and os.getenv("GITHUB_REF") == "refs/heads/main", "Expected a main push in the upstream repository")
    head = run("git", "rev-parse", "HEAD").strip()
    tagged = run("git", "rev-parse", f"{TAG}^{{commit}}").strip()
    require(tagged == head == os.environ["GITHUB_SHA"], "Release tag does not point to the tested commit")
    check(directory)
    files = sorted(directory.iterdir())

    def gh(*args):
        return run("gh", "release", *args, "--repo", REPO)

    with tempfile.TemporaryDirectory() as temp:
        existing = json.loads(gh("list", "--json", "tagName,isDraft", "--limit", "100"))
        match = next((entry for entry in existing if entry["tagName"] == TAG), None)
        if not match or match["isDraft"]:
            description = Path(temp) / "release.md"
            description.write_text(notes(), encoding="utf-8")
            if not match:
                gh("create", TAG, "--draft", "--verify-tag", "--title", f"chat {TAG}",
                   "--notes-file", description)
            else:
                gh("edit", TAG, "--notes-file", description)
            gh("upload", TAG, *files, "--clobber")
        # A retry may resume a draft. Never replace a public release.
        release = json.loads(gh("view", TAG, "--json", "assets,isDraft"))
        expected = {p.name: p.stat().st_size for p in files}
        require({asset["name"]: asset["size"] for asset in release["assets"]} == expected,
                "Incomplete or unexpected release assets")
        downloaded = Path(temp) / "downloaded"
        gh("download", TAG, "--dir", downloaded)
        for file in files:
            actual = sha256((downloaded / file.name).read_bytes()).digest()
            require(actual == sha256(file.read_bytes()).digest(), f"Upload mismatch in {file.name}")
        if release["isDraft"]:
            gh("edit", TAG, "--draft=false", "--latest")
    live = json.loads(gh("view", TAG, "--json", "url,isDraft,assets"))
    require(not live["isDraft"] and len(live["assets"]) == len(files), "Release is incomplete")
    print(live["url"])


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--publish", type=Path, metavar="ARCHIVE_DIR",
                        help="publish a tagged build from GitHub Actions")
    args = parser.parse_args()
    if args.publish:
        publish(args.publish.resolve())
    else:
        print(notes())
