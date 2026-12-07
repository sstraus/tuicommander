#!/usr/bin/env python3
"""Structured steps for the TUICommander release graph; Git writes stay in the guarded wrapper."""
import json
import re
import subprocess
import sys


def run(*argv, cwd=None):
    result = subprocess.run(argv, cwd=cwd, capture_output=True, text=True, check=False)
    if result.returncode:
        raise ValueError(result.stderr.strip()[-4000:] or f'{argv[0]} exited {result.returncode}')
    return result.stdout.strip()


def sha(value):
    if not re.fullmatch(r'[0-9a-f]{40}', value):
        raise ValueError('expected a full Git SHA')
    return value


def step(phase, inputs):
    version = inputs['version']
    if not re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?', version):
        raise ValueError('expected a stable or prerelease version')
    commit = sha(inputs['commit'])
    if phase in ('inspect', 'verify', 'tag'):
        branch = inputs['branch']
        branches = {f'release/{version}', f'fix/release-{version}-public'}
        if version == '2.1.2':
            branches.update({'fix/release-2.1.2-llvm22-public',
                             'fix/release-2.1.2-llvm22-download-public',
                             'fix/release-2.1.2-llvm22-sha-public',
                             'fix/release-2.1.2-windows-git-public',
                             'fix/release-2.1.2-test-roots-public',
                             'fix/release-2.1.2-ci-budget-public'})
        if branch not in branches:
            raise ValueError('expected this version’s public candidate branch')
        root = 'repos/sstraus/tuicommander'
        ref = json.loads(run('gh', 'api', f'{root}/git/ref/heads/{branch}'))
        if ref['object']['type'] != 'commit' or ref['object']['sha'] != commit:
            raise ValueError('public branch does not point to the exact candidate')
        if run('git', 'show', '-s', '--format=%s', commit) != f'release: tuicommander {version}':
            raise ValueError('candidate version does not match')
        tree = sha(run('git', 'rev-parse', f'{commit}^{{tree}}'))
        if phase == 'inspect':
            notes = run('git', 'show', '-s', '--format=%B', commit)
            return dict(tree=tree, evidence=f'Commit: {commit}\nTree: {tree}\nBranch: {branch}\n\n{notes}')
        endpoint = f'{root}/actions/workflows/ci.yml/runs?head_sha={commit}&event=push&per_page=100'
        runs = json.loads(run('gh', 'api', endpoint))['workflow_runs']
        exact = [r for r in runs if r['head_sha'] == commit and r['head_branch'] == branch
                 and r['event'] == 'push' and r['path'] == '.github/workflows/ci.yml'
                 and r.get('head_repository', {}).get('full_name') == 'sstraus/tuicommander']
        latest = max(exact, key=lambda r: r['id'], default=None)
        if latest is None or latest['status'] != 'completed' or latest['conclusion'] != 'success':
            raise ValueError('public push CI is not green for the exact candidate')
        if phase == 'verify':
            return dict(evidence=f'Candidate: {commit}\nPublic CI run: {latest["id"]}\nBranch: {branch}')
        receipt = json.loads(run(sys.executable, 'scripts/publish-snapshot.py', 'release',
                                 '--phase', 'tag', '--version', version, '--tool', sys.argv[2],
                                 '--commit', commit))
        if receipt['commit'] != commit or receipt['ref'] != f'refs/tags/v{version}':
            raise ValueError('tag wrapper returned a different candidate or ref')
        return dict(evidence=f'Candidate: {commit}\nRef: {receipt["ref"]}')
    if phase != 'assets':
        raise ValueError('unknown release workflow step')
    tag = f'v{version}'
    root = 'repos/sstraus/tuicommander'
    ref = json.loads(run('gh', 'api', f'{root}/git/ref/tags/{tag}'))
    if ref['object']['type'] != 'commit' or ref['object']['sha'] != commit:
        raise ValueError('public release tag does not identify the candidate')
    release = json.loads(run('gh', 'api', f'{root}/releases/tags/{tag}'))
    if release['tag_name'] != tag or release['draft'] is not False or release['prerelease'] != ('-' in version):
        raise ValueError('release is not published on the expected channel')
    names = {a['name'] for a in release['assets'] if a['state'] == 'uploaded' and a['size'] > 0}
    expected = {'latest.json', f'TUICommander_{version}_aarch64.dmg',
                'TUICommander_aarch64.app.tar.gz', f'TUICommander_{version}_x64-setup.exe'}
    for ext, arm_arch in (('deb', 'arm64'), ('AppImage', 'aarch64')):
        expected.update(f'TUICommander_{version}_{arch}.{ext}' for arch in ('amd64', arm_arch))
    for arch in ('x86_64', 'aarch64'):
        expected.add(f'TUICommander-{version}-1.{arch}.rpm')
    for target, extension in (('x86_64-unknown-linux-gnu', ''), ('aarch64-unknown-linux-gnu', ''),
                              ('x86_64-pc-windows-msvc', '.exe'), ('aarch64-apple-darwin', '')):
        expected.update(f'{binary}-{target}{extension}' for binary in ('tuic-remote', 'tuic-bridge'))
    missing = expected - names
    if missing:
        raise ValueError(f'missing uploaded assets: {", ".join(sorted(missing))}')
    return dict(evidence=f'Candidate: {commit}\nTag: {tag}\nVerified inventory: {len(expected)} assets')


def main():
    request = json.load(sys.stdin)
    try:
        data = step(sys.argv[1], request['inputs'])
    except (ValueError, OSError, KeyError) as error:
        print(str(error), file=sys.stderr)
        return 1
    print(json.dumps(dict(version=1, identity=request['identity'], outcome='ok',
                          data=data, artifacts={})))
    return 0


if __name__ == '__main__':
    sys.exit(main())
