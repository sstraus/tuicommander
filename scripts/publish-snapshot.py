#!/usr/bin/env python3
"""Wire Make publication targets to the shared public-snapshot policy."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys


def run(*args):
    return subprocess.run(args, check=True, text=True, capture_output=True).stdout.strip()


def publish(args):
    repo = run('git', 'rev-parse', '--show-toplevel')

    def git(*argv):
        return run('git', '-C', repo, *argv)

    def tool(action, *argv):
        return run(sys.executable, args.tool, action, '--repo', repo,
                   '--name', 'tuicommander', *argv)

    def remote_ref(ref):
        result = git('ls-remote', 'origin', ref).split()
        return result[0] if result else ''

    if args.action == 'release':
        if not args.phase:
            raise ValueError('set RELEASE_PHASE to prepare, publish, verify, integrate, or tag')
        if args.phase == 'prepare':
            if not args.notes or args.commit:
                raise ValueError('prepare requires RELEASE_NOTES without RELEASE_COMMIT')
            if git('status', '--porcelain'):
                raise ValueError('working tree is dirty; commit the reviewed source first')
            source = git('rev-parse', 'refs/heads/master')
            if git('rev-parse', 'HEAD') != source:
                raise ValueError('prepare must run at private master')
            config = json.loads(git('show', f'{source}:src-tauri/tauri.conf.json'))
            if args.version != config['version']:
                raise ValueError('release version does not match the source manifest')
        else:
            if not args.commit:
                raise ValueError(f'{args.phase} requires RELEASE_COMMIT')
            commit = git('rev-parse', '--verify', '--end-of-options', args.commit + '^{commit}')
            if commit != args.commit:
                raise ValueError('RELEASE_COMMIT must be the full reviewed snapshot SHA')
            if git('show', '-s', '--format=%s', commit) != f'release: tuicommander {args.version}':
                raise ValueError('release version does not match the snapshot')

    # Refresh only public refs; never merge them into private development master.
    # Both are refreshed for every action: the snapshot tool refuses a source that
    # lacks a contributor commit on either one.
    git('fetch', '--no-tags', 'origin',
        '+refs/heads/main:refs/remotes/origin/main')
    if remote_ref('refs/heads/nightly'):
        git('fetch', '--no-tags', 'origin',
            '+refs/heads/nightly:refs/remotes/origin/nightly')
    else:
        git('update-ref', '-d', 'refs/remotes/origin/nightly')

    if args.action == 'imports':
        pending = json.loads(tool('imports', '--source', 'refs/heads/master'))
        for item in pending:
            print(f"{item['commit'][:10]} {item['author']}: {item['subject']}")
        return
    if args.action == 'release':
        destination = f'refs/heads/release/{args.version}'
        if args.phase == 'prepare':
            frozen = json.loads(tool('freeze', '--source', source, '--cut-point', source,
                                     '--version', args.version, '--notes', args.notes))
            snapshot = json.loads(tool('export', '--version', args.version,
                                       '--candidate', str(frozen['number'])))
            tool('preflight', '--commit', snapshot['commit'])
            tool('guard', '--commit', snapshot['commit'], '--destination', snapshot['ref'])
            print(json.dumps(snapshot))
            return
        # publish starts public CI on release/<version>; verify and integrate move
        # public main only when that CI run is green on the exact candidate.
        if args.phase in ('verify', 'integrate'):
            destination = 'refs/heads/main'
        if args.phase == 'tag':
            if commit != git('rev-parse', 'refs/remotes/origin/main'):
                raise ValueError('public main must fast-forward to the reviewed snapshot before tagging')
            destination = f'refs/tags/v{args.version}'
        options = ['--commit', commit, '--destination', destination]
        if args.phase == 'verify':
            options.append('--dry-run')
        print(tool('push', *options))
        return

    if git('status', '--porcelain'):
        raise ValueError('working tree is dirty; commit the reviewed source first')
    source = git('rev-parse', 'refs/heads/master')
    options = ['--date', args.date] if args.date else []
    snapshot = json.loads(tool('nightly', '--source', source, *options))
    commit, destination = snapshot['commit'], snapshot['ref']
    tool('push', '--commit', commit, '--destination', destination)

    # Move the nightly tag only to the snapshot accepted on the nightly branch.
    if remote_ref('refs/heads/nightly') != commit:
        raise ValueError('public nightly changed before its tag could move')
    tag = 'refs/tags/nightly'
    previous = remote_ref(tag)
    git('-c', 'remote.origin.mirror=false', 'push', '--no-follow-tags',
        '--no-mirror', '--recurse-submodules=no',
        f'--force-with-lease={tag}:{previous}', 'origin', f'{commit}:{tag}')
    print(json.dumps({'commit': commit, 'ref': destination}))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=['nightly', 'release', 'imports'])
    parser.add_argument('--tool', default=str(Path.home() /
                        'Gits/personal/orchestrator/tools/release/snapshot.py'))
    parser.add_argument('--notes', default='')
    parser.add_argument('--date', default='')
    parser.add_argument('--version', default='')
    parser.add_argument('--commit', default='')
    parser.add_argument('--phase', choices=['', 'prepare', 'publish', 'verify', 'integrate', 'tag'],
                        default='')
    args = parser.parse_args()
    if args.action == 'release' and not args.version:
        args.version = json.loads(Path('src-tauri/tauri.conf.json').read_text())['version']
    try:
        publish(args)
    except subprocess.CalledProcessError as error:
        print(error.stderr.strip() or 'publication command failed', file=sys.stderr)
        return 1
    except (ValueError, OSError) as error:
        print(f'publication: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
