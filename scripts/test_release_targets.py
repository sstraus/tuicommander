"""Publication contracts exercised against local bare Git remotes only."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
TOOL = Path(os.environ.get('SNAPSHOT_TOOL', str(Path.home() /
            'Gits/personal/orchestrator/tools/release/snapshot.py')))


class ReleaseTargets(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=os.environ['TUIC_TEST_TMP_ROOT'])
        self.addCleanup(self.temp.cleanup)
        self.base = Path(self.temp.name)
        self.repo = self.base / 'repo'
        self.remote = self.base / 'public.git'
        self.repo.mkdir()
        self.run_cmd('git', 'init', '--bare', str(self.remote))
        self.git('init', '-b', 'main')
        self.git('config', 'user.name', 'Release Fixture')
        self.git('config', 'user.email', 'fixture@example.invalid')
        self.git('config', 'commit.gpgsign', 'false')
        self.git('config', 'tag.gpgsign', 'false')
        shutil.copy(ROOT / 'Makefile', self.repo)
        (self.repo / 'scripts').mkdir()
        if (ROOT / 'scripts/publish-snapshot.py').exists():
            shutil.copy(os.environ.get('PUBLISH_SNAPSHOT_WRAPPER', ROOT / 'scripts/publish-snapshot.py'),
                        self.repo / 'scripts/publish-snapshot.py')
        # These tests cover publication, not dependency installation or a real VM.
        fixture_tools = self.base / 'tools'
        shutil.copytree(TOOL.parents[1], fixture_tools, ignore=shutil.ignore_patterns('__pycache__'))
        self.tool = fixture_tools / 'release/snapshot.py'
        (fixture_tools / 'vm/tuic-winlab.py').write_text('import sys\nassert "--tuic-filter" in sys.argv\n')
        (self.repo / 'scripts/release-fast.sh').write_text('[ "$1" = frontend ]\n')
        (self.repo / 'scripts/release-fast-nextest-filter.txt').write_text('kind(lib)\n')
        executable = self.base / 'bin/pnpm'
        executable.parent.mkdir()
        executable.write_text('#!/bin/sh\n[ "$*" = "install --frozen-lockfile --prefer-offline" ]\n')
        executable.chmod(0o755)
        self.env = dict(os.environ, TUIC_SESSION='', PATH=str(executable.parent) + os.pathsep + os.environ['PATH'])
        (self.repo / 'src-tauri').mkdir()
        (self.repo / 'src-tauri/Cargo.toml').write_text('[workspace.package]\nversion = "2.0.1"\n')
        (self.repo / 'src-tauri/tauri.conf.json').write_text('{"version":"2.0.1"}')
        self.git('add', '.')
        self.git('commit', '-m', 'public baseline')
        self.public = self.git('rev-parse', 'HEAD')
        self.git('remote', 'add', 'origin', str(self.remote))
        self.git('push', 'origin', 'main')
        self.git('branch', '-m', 'main', 'master')
        (self.repo / 'stories').mkdir()
        (self.repo / 'stories/private.md').write_text('Private development record\n')
        (self.repo / 'app.txt').write_text('new public behavior\n')
        self.git('add', '.')
        self.git('commit', '-m', 'private development')
        self.private = self.git('rev-parse', 'HEAD')
        self.notes = self.base / 'notes.json'
        self.notes.write_text(json.dumps({'Fixes': ['Preserve saved preferences']}))

    def run_cmd(self, *args, ok=True):
        result = subprocess.run(args, cwd=self.repo, text=True, capture_output=True,
                                env=getattr(self, 'env', None))
        if ok:
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return result

    def git(self, *args):
        return self.run_cmd('git', *args).stdout.strip()

    def remote_ref(self, name):
        return self.git('ls-remote', 'origin', name).split()[0]

    def make(self, target, *args, ok=True):
        return self.run_cmd('make', target, f'SNAPSHOT_TOOL={self.tool}',
                            f'RELEASE_NOTES={self.notes}', *args, ok=ok)

    def assert_snapshot(self, commit, parent):
        self.assertEqual(self.git('show', '-s', '--format=%P', commit), parent)
        self.assertNotIn('stories/', self.git('ls-tree', '-r', '--name-only', commit))
        self.assertEqual(self.remote_ref('refs/heads/main'), self.public)
        result = self.run_cmd('git', 'merge-base', '--is-ancestor', self.private, commit, ok=False)
        self.assertEqual(result.returncode, 1, 'private development ancestry reached public remote')

    # Catches: make nightly sends private master and moves a different tag.
    def test_nightly_keeps_main_private_and_moves_only_nightly_snapshot_and_tag(self):
        self.make('nightly', 'NIGHTLY_DATE=2026-11-02')
        self.assertEqual(self.remote_ref('refs/heads/main'), self.public,
                         'make nightly published private master')
        commit = self.remote_ref('refs/heads/nightly')
        self.assert_snapshot(commit, self.public)
        self.assertEqual(self.remote_ref('refs/tags/nightly'), commit)
        self.assertEqual(self.git('ls-remote', 'origin', 'refs/tags/tip'), '')
        self.make('nightly', 'NIGHTLY_DATE=2026-11-03')
        self.assert_snapshot(self.remote_ref('refs/heads/nightly'), commit)
        self.assertNotEqual(self.make('nightly', 'NIGHTLY_DATE=2026-11-03', ok=False).returncode, 0)

    # Catches: nightly reads stale local main or unmerged HEAD instead of private master.
    def test_nightly_never_publishes_stale_main_or_unmerged_head_instead_of_private_master(self):
        self.git('branch', 'main', self.public)
        self.git('branch', 'unmerged-preview')
        self.git('symbolic-ref', 'HEAD', 'refs/heads/unmerged-preview')
        (self.repo / 'app.txt').write_text('unfinished feature, not merged into master\n')
        self.git('add', 'app.txt')
        self.git('commit', '-m', 'unfinished feature')
        self.make('nightly', 'NIGHTLY_DATE=2026-11-02')
        snapshot = self.remote_ref('refs/heads/nightly')
        self.assertEqual(self.git('show', f'{snapshot}:app.txt'),
                         'new public behavior',
                         'nightly must publish private master, not stale main or unmerged HEAD')

    # Catches: release tags private HEAD before the public PR is integrated.
    def test_release_tags_only_the_integrated_snapshot(self):
        commit = self.candidate()['commit']
        self.assertNotEqual(self.make('github-release', 'RELEASE_PHASE=tag',
                                      f'RELEASE_COMMIT={commit}', ok=False).returncode, 0)
        self.assertEqual(self.git('ls-remote', 'origin', 'refs/tags/v2.0.1'), '')
        # Seed the integrated state, not the release-branch publication prerequisite.
        self.git('push', 'origin', f'{commit}:refs/heads/main')
        self.make('github-release', 'RELEASE_PHASE=tag', f'RELEASE_COMMIT={commit}')
        self.assertEqual(self.remote_ref('refs/tags/v2.0.1'), commit)
        self.assertEqual(self.git('show', '-s', '--format=%B', commit),
                         'release: tuicommander 2.0.1\n\nFixes: Preserve saved preferences')

    def candidate(self):
        self.git('update-ref', 'refs/remotes/private/master', self.private)
        self.git('update-ref', 'refs/remotes/private/release/2.0.1', self.private)
        output = self.make('github-release', 'RELEASE_PHASE=prepare').stdout
        return json.loads(output)

    # Catches: candidate preparation publishes before review, or a phase dispatches
    # to an action the shared tool no longer has (the removed private CI precheck).
    def test_prepare_is_local_and_only_supported_phases_dispatch(self):
        before = self.git('ls-remote', 'origin')
        candidate = self.candidate()
        self.assert_snapshot(candidate['commit'], self.public)
        self.assertEqual(candidate['tree'], self.git('rev-parse', f"{candidate['commit']}^{{tree}}"))
        self.assertEqual(candidate['source'], self.private)
        self.assertEqual(self.git('ls-remote', 'origin'), before)
        wrong_version = self.make('github-release', 'RELEASE_PHASE=prepare', 'V=2.0.2', ok=False)
        self.assertNotEqual(wrong_version.returncode, 0)
        self.assertIn('source manifest', wrong_version.stderr)
        precheck = self.make('github-release', 'RELEASE_PHASE=precheck',
                             f"RELEASE_COMMIT={candidate['commit']}", ok=False)
        self.assertNotEqual(precheck.returncode, 0)
        # Refused by the Make wrapper itself, before the shared tool is called.
        self.assertIn("argument --phase: invalid choice: 'precheck'", precheck.stderr)
        self.assertEqual(self.git('ls-remote', 'origin'), before)

    # Catches: publish moves public main before public CI, a phase regenerates the
    # reviewed candidate from a new HEAD, verify actually pushes, or integrate skips CI.
    def test_publish_verify_integrate_move_the_same_candidate_in_order(self):
        commit = self.candidate()['commit']
        self.git('commit', '--allow-empty', '-m', 'later private development')
        adapter = self.base / 'ci-fixture.py'
        green = self.base / 'ci-green'
        # Replace only the shared tool's hosted CI query. Git guard, dry-run,
        # and push still run against the disposable bare remote.
        adapter.write_text(
            'import pathlib, sys\n'
            f'sys.path.insert(0, {str(self.tool.parent)!r})\n'
            'import snapshot\n'
            'def check_ci(repo, commit, branch):\n'
            f' assert commit == {commit!r}, commit\n'
            f' if not pathlib.Path({str(green)!r}).exists(): raise ValueError("public CI is not green")\n'
            ' return 42\n'
            'snapshot.check_ci = check_ci\n'
            "snapshot.github_slug = lambda url: 'fixture/tuicommander'\n"
            'sys.exit(snapshot.main())\n')
        args = (f'RELEASE_COMMIT={commit}', f'SNAPSHOT_TOOL={adapter}')
        self.make('github-release', 'RELEASE_PHASE=publish', *args)
        self.assertEqual(self.remote_ref('refs/heads/release/2.0.1'), commit)
        self.assertEqual(self.remote_ref('refs/heads/main'), self.public)
        refused = self.make('github-release', 'RELEASE_PHASE=integrate', *args, ok=False)
        self.assertNotEqual(refused.returncode, 0)
        self.assertIn('public CI is not green', refused.stderr)
        self.assertEqual(self.remote_ref('refs/heads/main'), self.public)
        green.touch()
        receipt = json.loads(self.make('github-release', 'RELEASE_PHASE=verify', *args).stdout)
        self.assertTrue(receipt['dry_run'])
        self.assertEqual(receipt['ci_run'], 42)
        self.assertEqual(self.remote_ref('refs/heads/main'), self.public)
        self.make('github-release', 'RELEASE_PHASE=integrate', *args)
        self.assertEqual(self.remote_ref('refs/heads/main'), commit)
        self.assertEqual(self.git('ls-remote', 'origin', 'refs/tags/v2.0.1'), '')

    # Catches: a target trusts snapshot creation and transmits private ancestors.
    def test_both_targets_guard_creation_output_before_sending_private_ancestry(self):
        adapter = self.base / 'creation-fault.py'
        for target, subject in (('nightly', 'nightly: 2026-11-02'),
                                ('github-release', 'release: tuicommander 2.0.1\n\nFixes: Preserve preferences')):
            with self.subTest(target=target):
                self.git('commit', '--allow-empty', '-m', subject)
                candidate = self.git('rev-parse', 'HEAD')
                # Inject only a creation fault; the real shared guard and push run.
                adapter.write_text(
                    'import json, subprocess, sys\n'
                    "if sys.argv[1] == 'freeze': print(json.dumps({'number': 1}))\n"
                    "elif sys.argv[1] == 'preflight': pass\n"
                    "elif sys.argv[1] in ('export', 'nightly'):\n"
                    f" print(json.dumps({{'commit': '{candidate}', 'ref': "
                    f"'refs/heads/{'nightly' if target == 'nightly' else 'release/2.0.1'}'}}))\n"
                    'else:\n'
                    f' sys.exit(subprocess.call([sys.executable, {str(self.tool)!r}, *sys.argv[1:]]))\n')
                before = self.git('ls-remote', 'origin')
                phase = ('RELEASE_PHASE=prepare',) if target == 'github-release' else ()
                result = self.make(target, f'SNAPSHOT_TOOL={adapter}', *phase, ok=False)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('sole parent', result.stderr)
                self.assertEqual(self.git('ls-remote', 'origin'), before)

    # Catches: either target bypasses the shared scanner after creation fails.
    def test_both_targets_refuse_secret_content_without_changing_remote_refs(self):
        (self.repo / 'leak.txt').write_text('-----BEGIN ' + 'PRIVATE KEY-----\n')
        self.git('add', '.')
        self.git('commit', '-m', 'unsafe content')
        self.git('update-ref', 'refs/remotes/private/master', 'HEAD')
        self.git('update-ref', 'refs/remotes/private/release/2.0.1', 'HEAD')
        before = self.git('ls-remote', 'origin')
        for target in ('nightly', 'github-release'):
            with self.subTest(target=target):
                phase = ('RELEASE_PHASE=prepare',) if target == 'github-release' else ()
                result = self.make(target, *phase, ok=False)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('secret pattern', result.stderr)
                self.assertEqual(self.git('ls-remote', 'origin'), before)


if __name__ == '__main__':
    unittest.main()
