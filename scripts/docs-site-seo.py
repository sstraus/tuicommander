#!/usr/bin/env python3
"""Add search metadata to the public mdBook build."""

import sys
import xml.etree.ElementTree as ET
from pathlib import Path
from urllib.parse import quote

DOCS_URL = "https://tuicommander.com/docs/"
SITEMAP_NS = "http://www.sitemaps.org/schemas/sitemap/0.9"
NON_CHAPTERS = {"404.html", "print.html", "toc.html", "examples/sdk-test.html"}


def main():
    directory = Path(sys.argv[1])
    if not (directory / "index.html").is_file():
        raise SystemExit(f"mdBook output is missing from {directory}")

    sitemap = ET.Element("urlset", xmlns=SITEMAP_NS)
    for page in sorted(directory.rglob("*.html")):
        relative = page.relative_to(directory).as_posix()
        if relative in NON_CHAPTERS:
            continue
        url = DOCS_URL if relative == "index.html" else DOCS_URL + quote(relative)
        html = page.read_text(encoding="utf-8")
        if '</head>' not in html:
            raise SystemExit(f"Missing head element in {page}")
        canonical = f'<link rel="canonical" href="{url}">'
        page.write_text(html.replace("</head>", f"    {canonical}\n</head>", 1), encoding="utf-8")
        ET.SubElement(ET.SubElement(sitemap, "url"), "loc").text = url

    ET.indent(sitemap)
    ET.ElementTree(sitemap).write(directory / "sitemap.xml", encoding="utf-8", xml_declaration=True)


if __name__ == "__main__":
    main()
