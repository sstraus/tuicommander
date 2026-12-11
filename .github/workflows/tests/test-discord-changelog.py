"""Discord changelog messages: section bounds, the 2000-character limit, no pings."""

import importlib.util
import json
from pathlib import Path
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[3]
spec = importlib.util.spec_from_file_location("discord_changelog", ROOT / "scripts/discord-changelog.py")
dc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(dc)

CHANGELOG = """# Changelog

## [Unreleased]

- unreleased entry

## [2.1.3] - 2026-12-06

### Fixes

- fix one

## [2.1.2] - 2026-11-19

- older entry
"""


class DiscordChangelogTests(unittest.TestCase):
    def test_webhook_url_strips_whitespace_and_rejects_bad_secrets_without_echoing_them(self):
        url = "https://discord.com/api/webhooks/123456/fake-token"
        self.assertEqual(dc.webhook_url(f" \r\n{url}\t"), url)
        for value in ("", "123456", f'"{url}"', "https://example.com/api/webhooks/123456/private-token"):
            with self.subTest(value=value), self.assertRaises(SystemExit) as caught:
                dc.webhook_url(value)
            self.assertIn("DISCORD_CHANGELOG_WEBHOOK", str(caught.exception))
            if value:
                self.assertNotIn(value, str(caught.exception))

    def test_section_stops_at_the_next_version(self):
        self.assertEqual(dc.changelog_section(CHANGELOG, "2.1.3"), "### Fixes\n\n- fix one")

    def test_missing_section_falls_back_to_the_release_link(self):
        messages = dc.build_messages(CHANGELOG, "v9.9.9", "o/r")
        self.assertEqual(len(messages), 1)
        self.assertIn("See the release notes: https://github.com/o/r/releases/tag/v9.9.9", messages[0])

    def test_long_section_keeps_every_line_in_order_under_the_limit(self):
        lines = [f"- entry {i:04d} " + "x" * 80 for i in range(300)]
        messages = dc.split_messages("\n".join(lines))
        self.assertGreater(len(messages), 10)
        self.assertTrue(all(len(m) <= 2000 for m in messages))
        self.assertEqual("\n".join(messages).splitlines(), lines)

    def test_overlong_line_is_cut_without_losing_text(self):
        line = "y" * 4500
        messages = dc.split_messages(f"head\n{line}\ntail")
        self.assertTrue(all(len(m) <= 2000 for m in messages))
        self.assertEqual("".join(messages).replace("\n", ""), f"head{line}tail")

    def test_post_disables_mentions_and_link_previews(self):
        sent = []

        class Response:
            def __enter__(self):
                return self

            def __exit__(self, *exc):
                return False

        def urlopen(request, timeout):
            sent.append(json.loads(request.data))
            return Response()

        with patch.object(dc.urllib.request, "urlopen", urlopen):
            dc.post("https://discord.invalid/hook", "@everyone fixed")
        self.assertEqual(sent[0]["allowed_mentions"], {"parse": []})
        self.assertEqual(sent[0]["flags"], 4)


if __name__ == "__main__":
    unittest.main()
