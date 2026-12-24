#!/usr/bin/env python3
"""Check language coverage, local destinations, anchors and shared shell examples."""
from pathlib import Path
import re
import unicodedata
from urllib.parse import unquote, urlparse
from xml.etree import ElementTree

ROOT = Path(__file__).resolve().parent.parent
DOCS = ROOT / "docs"
CN = DOCS / "zh-CN"


def targets(text):
    stripped = re.sub(r"^\x60\x60\x60.*?^\x60\x60\x60", "", text, flags=re.M | re.S)
    stripped = re.sub(r"\x60[^\x60]*\x60", "", stripped)
    return re.findall(r"\]\(([^)]+)\)", stripped)


def anchors(path):
    slugs = set()
    for title in re.findall(r"^#+ (.*)$", path.read_text(), re.M):
        title = re.sub(r"\[([^]]*)\]\([^)]+\)", r"\1", title)
        slug = "".join(c for c in title.lower() if c in " -_" or
                       unicodedata.category(c)[0] in "LMN").replace(" ", "-")
        n = 0
        while (slug if n == 0 else f"{slug}-{n}") in slugs:
            n += 1
        slugs.add(slug if n == 0 else f"{slug}-{n}")
    return slugs


def check(path):
    links = set()
    for target in targets(path.read_text()):
        url = urlparse(target)
        if url.scheme:
            assert url.scheme in {"https", "http"}, (path, target)
            continue
        dest = (path.parent / unquote(url.path)).resolve() if url.path else path
        assert dest.is_relative_to(ROOT) and dest.exists(), (path, target)
        links.add(dest)
        if url.fragment:
            assert unquote(url.fragment) in anchors(dest), (path, target, "missing heading")
    return links


def examples(path):
    return re.findall(r"^\x60\x60\x60sh\n(.*?)^\x60\x60\x60", path.read_text(), re.M | re.S)


def main():
    pairs = [(ROOT / f"{base}.md", ROOT / f"{base}.zh-CN.md") for base in ("README", "CHANGELOG")]
    for file in sorted(DOCS.rglob("*.md")):
        if not file.is_relative_to(CN):
            pairs.append((file, CN / file.relative_to(DOCS)))
    check(ROOT / "AGENTS.md")
    for en, zh in pairs:
        assert zh.is_file(), (en, "translation missing")
        assert zh in check(en), (en, "missing Chinese switch")
        assert en in check(zh), (zh, "missing English switch")
        assert re.search(r"[\u4e00-\u9fff]", zh.read_text()), (zh, "no Chinese text")
        assert examples(en) == examples(zh), (en, "shell commands differ")
    for file in CN.rglob("*.md"):
        assert (DOCS / file.relative_to(CN)).is_file(), (file, "missing English source")
    image = ElementTree.parse(DOCS / "assets/terminal.svg").getroot()
    svg = "{http://www.w3.org/2000/svg}"
    assert image.attrib["preserveAspectRatio"] == "xMidYMid meet"
    assert image.attrib["viewBox"] == f'0 0 {image.attrib["width"]} {image.attrib["height"]}'
    assert not list(image.iter(svg + "text")), "browser fonts can change terminal geometry"
    paths = {p.attrib["id"] for p in image.iter(svg + "path")}
    assert len(paths) > 50
    for elem in image.iter():
        assert "textLength" not in elem.attrib
        if elem.tag == svg + "use":
            ref = elem.attrib["{http://www.w3.org/1999/xlink}href"]
            assert ref.startswith("#") and ref[1:] in paths
        transform = elem.attrib.get("transform", "")
        for match in re.finditer(r"scale\(([\d.]+) (-?[\d.]+)\)", transform):
            assert float(match[1]) == abs(float(match[2])), "glyph proportions changed"
    assert len(list(image.iter(svg + "use"))) > 500
    print(f"PASS  {len(pairs)} English and Chinese document pairs, links, shell examples and SVG")


if __name__ == "__main__":
    main()
