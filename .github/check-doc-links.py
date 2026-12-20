#!/usr/bin/env python3
"""Check relative links and heading anchors in the repo's Markdown.

Covers README.md, docs/**/*.md, packaging/README.md, CHANGELOG.md
and SECURITY.md. External URLs (http/https/mailto) are skipped --
this guards against renamed files/headings breaking the manual's
cross-links, not against the internet moving.

GitHub anchor slugs: lowercase, drop punctuation except '-' and
'_', spaces become '-', duplicate headings get '-1', '-2', ...
"""

import re
import sys
from pathlib import Path
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parent.parent
FILES = sorted(
    [ROOT / "README.md", ROOT / "CHANGELOG.md", ROOT / "SECURITY.md",
     ROOT / "packaging" / "README.md"]
    + list((ROOT / "docs").rglob("*.md"))
)

LINK_RE = re.compile(r"!?\[[^\]]*\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
HEADING_RE = re.compile(r"^#{1,6}\s+(.*?)\s*#*\s*$", re.M)
FENCE_RE = re.compile(r"^```.*?^```", re.M | re.S)
INLINE_CODE_RE = re.compile(r"`[^`]*`")


def slug(heading: str) -> str:
    text = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", heading)
    text = text.replace("`", "").strip().lower()
    text = re.sub(r"[^\w\s-]", "", text, flags=re.UNICODE)
    return text.replace(" ", "-")


def anchors(path: Path) -> set:
    text = FENCE_RE.sub("", path.read_text(encoding="utf-8"))
    seen, out = {}, set()
    for match in HEADING_RE.finditer(text):
        base = slug(match.group(1))
        count = seen.get(base, 0)
        seen[base] = count + 1
        out.add(base if count == 0 else f"{base}-{count}")
    return out


def main() -> int:
    cache = {}
    errors = []
    for path in FILES:
        if not path.exists():
            continue
        text = INLINE_CODE_RE.sub("", FENCE_RE.sub("", path.read_text(encoding="utf-8")))
        for match in LINK_RE.finditer(text):
            target = unquote(match.group(1))
            if re.match(r"^(https?|mailto):", target):
                continue
            file_part, _, anchor = target.partition("#")
            dest = path if not file_part else (path.parent / file_part)
            try:
                dest = dest.resolve()
            except OSError:
                errors.append(f"{path.relative_to(ROOT)}: bad link {target}")
                continue
            if file_part and not dest.exists():
                errors.append(
                    f"{path.relative_to(ROOT)}: link to missing file {target}"
                )
                continue
            if anchor and dest.suffix == ".md":
                if dest not in cache:
                    cache[dest] = anchors(dest)
                if anchor not in cache[dest]:
                    errors.append(
                        f"{path.relative_to(ROOT)}: link to missing anchor {target}"
                    )
    for error in errors:
        print(error)
    print(f"checked {len(FILES)} markdown files, {len(errors)} broken links")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
