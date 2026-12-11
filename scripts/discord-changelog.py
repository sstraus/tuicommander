#!/usr/bin/env python3
"""Post the CHANGELOG section of a release to a Discord channel webhook."""

import argparse
import json
import os
from pathlib import Path
import re
import time
import urllib.error
import urllib.request


# Discord rejects message content above 2000 characters.
MAX_CHARS = 2000
# Discord sets SUPPRESS_EMBEDS with bit 2; otherwise every link gets a preview card.
SUPPRESS_EMBEDS = 1 << 2


def changelog_section(changelog: str, version: str) -> str:
    """Return the body under `## [version]`, up to the next `## [` heading."""
    lines = changelog.splitlines()
    head = f"## [{version}]"
    start = next((i for i, line in enumerate(lines) if line.startswith(head)), None)
    if start is None:
        return ""
    body = []
    for line in lines[start + 1 :]:
        if line.startswith("## ["):
            break
        body.append(line)
    return "\n".join(body).strip()


def split_messages(text: str, limit: int = MAX_CHARS) -> list[str]:
    """Split on line boundaries into messages of at most `limit` characters."""
    messages, current = [], ""
    for line in text.splitlines():
        # A single line longer than the limit is cut; Markdown lines are rarely this long.
        while len(line) > limit:
            if current:
                messages.append(current)
                current = ""
            messages.append(line[:limit])
            line = line[limit:]
        candidate = f"{current}\n{line}" if current else line
        if len(candidate) > limit:
            messages.append(current)
            current = line
        else:
            current = candidate
    if current.strip():
        messages.append(current)
    return [m.strip("\n") for m in messages if m.strip()]


def build_messages(changelog: str, tag: str, repo: str) -> list[str]:
    version = tag.removeprefix("v")
    url = f"https://github.com/{repo}/releases/tag/{tag}"
    section = changelog_section(changelog, version) or f"See the release notes: {url}"
    return split_messages(f"# TUICommander {tag}\n<{url}>\n\n{section}")


def webhook_url(value: str) -> str:
    """Normalize clipboard whitespace without logging the secret."""
    url = value.strip()
    if not re.fullmatch(r"https://(?:discord\.com|discordapp\.com)/api/webhooks/[0-9]+/[A-Za-z0-9_.-]+", url):
        raise SystemExit(
            "Set DISCORD_CHANGELOG_WEBHOOK to the full incoming webhook URL "
            "(https://discord.com/api/webhooks/<id>/<token>), without quotes."
        )
    return url


def post(webhook: str, content: str) -> None:
    payload = json.dumps(
        {"content": content, "allowed_mentions": {"parse": []}, "flags": SUPPRESS_EMBEDS}
    ).encode("utf-8")
    for _ in range(5):
        request = urllib.request.Request(
            webhook,
            data=payload,
            headers={"Content-Type": "application/json", "User-Agent": "tuicommander-release"},
        )
        try:
            with urllib.request.urlopen(request, timeout=30):
                return
        except urllib.error.HTTPError as error:
            if error.code != 429:
                raise SystemExit(f"Discord webhook returned HTTP {error.code}") from None
            time.sleep(float(json.load(error).get("retry_after", 1)))
    raise SystemExit("Discord webhook still rate limited after 5 attempts")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag")
    parser.add_argument("--changelog", type=Path, default=Path("CHANGELOG.md"))
    parser.add_argument("--repo", default="sstraus/tuicommander")
    parser.add_argument("--dry-run", action="store_true", help="print the messages only")
    args = parser.parse_args()

    messages = build_messages(args.changelog.read_text(encoding="utf-8"), args.tag, args.repo)
    if args.dry_run:
        print("\n\n----- message break -----\n\n".join(messages))
        return
    webhook = webhook_url(os.environ.get("DISCORD_WEBHOOK_URL", ""))
    for message in messages:
        post(webhook, message)
        time.sleep(1)  # Stay under the per-webhook burst limit; keep message order.


if __name__ == "__main__":
    main()
