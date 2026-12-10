"""Beta updater feed publication contracts (structural: the workflow cannot run locally)."""

from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[3]
WORKFLOWS = ROOT / ".github/workflows"
FEED = (WORKFLOWS / "beta-feed.yml").read_text()


class BetaFeedContracts(unittest.TestCase):
    def test_publisher_is_invoked_after_publication_only(self):
        # Catches: the beta feed invocation disappears again, or moves to a tag push.
        self.assertRegex(FEED, r"(?m)^on:\n  release:\n    types: \[published\]\n\npermissions:")
        self.assertNotRegex(FEED, r"(?m)^\s+(push|workflow_call|workflow_dispatch|schedule):")
        self.assertIn('bash scripts/publish-beta-feed.sh "$version"', FEED)

    def test_publisher_is_not_part_of_candidate_or_nightly_packaging(self):
        # Catches: a candidate draft or nightly build rewrites the public beta feed.
        for name in ["release", "desktop-packages", "nightly", "remote-daemon", "ci"]:
            with self.subTest(workflow=name):
                self.assertNotIn("publish-beta-feed", (WORKFLOWS / f"{name}.yml").read_text())

    def test_only_versioned_betas_run_and_cannot_retrigger(self):
        # Catches: stable, nightly or the rolling `beta` release start the job.
        condition = FEED.split("    if: >-\n", 1)[1].split("    timeout-minutes", 1)[0]
        for clause in [
            "github.event.release.prerelease",
            "startsWith(github.event.release.tag_name, 'v')",
            "contains(github.event.release.tag_name, '-beta.')",
            "!contains(github.event.release.tag_name, 'nightly')",
        ]:
            self.assertIn(clause, condition)
        self.assertIn("GH_TOKEN: ${{ github.token }}", FEED)
        self.assertNotRegex(FEED, r"secrets\.(?!GITHUB_TOKEN)")

    def test_runs_the_immutable_tag_with_exact_repository_and_commit(self):
        # Catches: the feed is published from the default branch tip instead of the released tag.
        self.assertIn("ref: refs/tags/${{ github.event.release.tag_name }}", FEED)
        self.assertIn('GITHUB_SHA="$(git rev-parse HEAD)"', FEED)
        self.assertIn('[[ "v$version" == "$RELEASE_TAG" ]]', FEED)
        self.assertNotIn("GITHUB_REPOSITORY=", FEED)  # the runner's own repository is exact

    def test_publications_are_serialized(self):
        # Catches: two concurrent publications interleave edits of the rolling beta release.
        self.assertRegex(FEED, r"concurrency:\n  group: beta-feed\n  cancel-in-progress: false")


if __name__ == "__main__":
    unittest.main()
