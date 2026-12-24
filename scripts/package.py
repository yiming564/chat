#!/usr/bin/env python3
"""Build or verify the ten native release archives. Only the standard library is needed."""
from argparse import ArgumentParser
from hashlib import sha256
from pathlib import Path
import io
import json
import os
import re
import struct
import subprocess
import tarfile
import tempfile
import zipfile


ROOT = Path(__file__).resolve().parents[1]
TARGETS = {
    "linux-x86_64": "x86_64-unknown-linux-gnu",
    "linux-aarch64": "aarch64-unknown-linux-gnu",
    "macos-x86_64": "x86_64-apple-darwin",
    "macos-aarch64": "aarch64-apple-darwin",
    "windows-x86_64": "x86_64-pc-windows-msvc",
}
PROGRAMS = ("chat", "chatd")
VERSION = re.search(r'^version = "(\d+\.\d+\.\d+)"$', (ROOT / "Cargo.toml").read_text("utf-8"), re.M)[1]


def run(*args, env=None):
    return subprocess.check_output(args, cwd=ROOT, env=env).decode("utf-8")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def names(program, platform):
    folder = f"{program}-{VERSION}-{platform}"
    windows = platform.startswith("windows")
    return folder, folder + (".zip" if windows else ".tar.gz"), program + (".exe" if windows else "")


def machine(data):
    """Check architecture in the executable itself, independently of its filename."""
    if data[:6] == b"\x7fELF\x02\x01":
        return {62: "linux-x86_64", 183: "linux-aarch64"}.get(struct.unpack_from("<H", data, 18)[0])
    if data[:4] == b"\xcf\xfa\xed\xfe":
        return {0x1000007: "macos-x86_64", 0x100000c: "macos-aarch64"}.get(struct.unpack_from("<I", data, 4)[0])
    if data[:2] == b"MZ":
        start = struct.unpack_from("<I", data, 0x3c)[0]
        if data[start:start + 6] == b"PE\0\0\x64\x86":
            return "windows-x86_64"
    return None


def notices(metadata, program):
    """Include normal dependencies for the selected platform and their published notices."""
    packages = {p["id"]: p for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    queue = [p["id"] for p in packages.values() if p["name"] == program and not p["source"]]
    seen = set()
    while queue:
        current = queue.pop()
        if current in seen:
            continue
        seen.add(current)
        for dependency in nodes[current]["deps"]:
            if any(k["kind"] is None for k in dependency["dep_kinds"]):
                queue.append(dependency["pkg"])
    entries = sorted((packages[k] for k in seen if packages[k]["source"]),
                     key=lambda p: (p["name"], p["version"]))
    require(entries, "No dependency notices")
    sections = ["Third-party Rust dependencies and license notices\n"]
    for package in entries:
        name, version = package["name"], package["version"]
        sections.extend([f"\n{name} {version} · {package['license'] or 'see notices'}",
                         f"https://crates.io/crates/{name}/{version}"])
        path = Path(package["manifest_path"]).parent
        for src in sorted(path.iterdir()):
            if src.is_file() and src.name.upper().startswith(("LICENSE", "LICENCE", "NOTICE", "COPYING", "COPYRIGHT")):
                sections.extend([src.name, src.read_text("utf-8", errors="replace")])
    return "\n".join(sections).encode("utf-8")


def smoke(program, executable):
    # Run the unpacked executable with an isolated profile and no credentials.
    env = {k: v for k, v in os.environ.items() if not k.startswith(("CHAT_", "GITHUB_", "GH_"))}
    env["CHAT_LANG"] = "en"
    require(run(executable, "--version", env=env).strip() == f"{program} {VERSION}", "Version mismatch")
    if program == "chat":
        require("Usage:" in run(executable, "--help", env=env), "Missing English help")
        env["CHAT_LANG"] = "zh-CN"
        require("用法" in run(executable, "--help", env=env), "Missing Chinese help")
        require(not run(executable, "--dir", executable.parent / "empty", "accounts", env=env).strip(),
                "Unexpected local account")
    else:
        require("--registration" in run(executable, "serve", "--help", env=env), "Missing service options")


def verify(directory, program, platform, native=False):
    folder, archive, binary = names(program, platform)
    file = directory / archive
    entries = [f"{folder}/{name}" for name in
               (binary, "LICENSE", "README.md", "README.zh-CN.md", "THIRD-PARTY.txt")]
    if program == "chat":
        entries.append(f"{folder}/SYNTAX-NOTICES.md")
    if file.suffix == ".zip":
        with zipfile.ZipFile(file) as z:
            require(sorted(z.namelist()) == sorted(entries) and z.testzip() is None, f"Invalid {archive}")
            data = z.read(entries[0])
    else:
        with tarfile.open(file, "r:gz") as tar:
            require(sorted(tar.getnames()) == sorted(entries) and all(m.isfile() for m in tar),
                    f"Invalid {archive}")
            member = tar.getmember(entries[0])
            require(member.mode & 0o111, f"Missing execute bit in {archive}")
            data = tar.extractfile(member).read()
    require(machine(data) == platform, f"Wrong architecture in {archive}")
    if native:
        with tempfile.TemporaryDirectory() as temp:
            executable = Path(temp) / binary
            executable.write_bytes(data)
            executable.chmod(0o755)
            smoke(program, executable)
    digest = sha256(file.read_bytes()).hexdigest()
    print(f"Verified {archive} ({len(data):,} executable bytes)")
    return f"{digest}  {archive}\n"


def build(directory, platform):
    triple = TARGETS[platform]
    require(f"host: {triple}" in run("rustc", "-vV").splitlines(), f"Expected a {triple} native runner")
    metadata = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked",
                              "--filter-platform", triple))
    release = Path(metadata["target_directory"]) / "release"
    directory.mkdir(parents=True, exist_ok=True)
    for program in PROGRAMS:
        folder, archive, binary = names(program, platform)
        contents = {
            binary: (release / binary).read_bytes(),
            "LICENSE": (ROOT / "LICENSE").read_bytes(),
            "README.md": readme("en"),
            "README.zh-CN.md": readme("zh-CN"),
            "THIRD-PARTY.txt": notices(metadata, program),
        }
        if program == "chat":
            generator = release / "examples" / ("syntax_notices" + Path(binary).suffix)
            contents["SYNTAX-NOTICES.md"] = run(generator).encode("utf-8")
        path = directory / archive
        if path.suffix == ".zip":
            with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as z:
                for name, payload in contents.items():
                    z.writestr(f"{folder}/{name}", payload)
        else:
            with tarfile.open(path, "w:gz", compresslevel=6) as tar:
                for name, payload in contents.items():
                    member = tarfile.TarInfo(f"{folder}/{name}")
                    member.mode = 0o755 if name == binary else 0o644
                    member.size = len(payload)
                    tar.addfile(member, io.BytesIO(payload))
        verify(directory, program, platform, native=True)


def readme(language):
    zh = language == "zh-CN"
    filename = "docs/zh-CN/install.md" if zh else "docs/install.md"
    content = (ROOT / filename).read_text("utf-8")
    # Keep the language switch local. Documentation links follow this exact tag.
    def link(match):
        path = match[1]
        if "://" in path or path.startswith("#"):
            return match[0]
        if path.endswith("install.md"):
            path = "README.md" if zh else "README.zh-CN.md"
        else:
            path = f"https://github.com/yiming564/chat/blob/v{VERSION}/{Path(filename).parent.as_posix()}/{path}"
        return f"]({path})"
    return re.sub(r"\]\(([^)]+)\)", link, content).encode("utf-8")


def check(directory):
    archives = {names(program, platform)[1] for platform in TARGETS for program in PROGRAMS}
    allowed = archives | {"SHA256SUMS"}
    files = set(p.name for p in directory.iterdir())
    require(archives <= files <= allowed, f"Unexpected or missing files: {files ^ archives}")
    checksums = "".join(verify(directory, program, platform)
                        for program in PROGRAMS for platform in sorted(TARGETS)).encode("ascii")
    path = directory / "SHA256SUMS"
    if path.exists():
        require(checksums == path.read_bytes(), "Release checksums do not match")
    else:
        path.write_bytes(checksums)


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["build", "verify"])
    parser.add_argument("directory", type=Path)
    parser.add_argument("--platform", choices=TARGETS)
    args = parser.parse_args()
    if args.action == "build":
        if not args.platform:
            parser.error("specify the native --platform for the build")
        build(args.directory, args.platform)
    else:
        check(args.directory)
