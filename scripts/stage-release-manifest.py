#!/usr/bin/env python3
"""Assemble the signed updater and checksums from one candidate draft."""
import datetime
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def gh(*args):
    return subprocess.check_output(['gh', *args])


def main(draft_id, tag):
    repo = os.environ['GITHUB_REPOSITORY']
    sha = os.environ['GITHUB_SHA']
    base = f'repos/{repo}/releases/{draft_id}'
    draft = json.loads(gh('api', base))
    if not draft['draft'] or draft['tag_name'] != tag or draft['target_commitish'] != sha:
        raise ValueError('release is not the expected candidate draft')
    version = json.loads(Path('src-tauri/tauri.conf.json').read_text())['version']
    assets = {asset['name']: asset for asset in draft['assets']}
    targets = {}
    required = {f'TUICommander_{version}_aarch64.dmg', 'SHA256SUMS-Linux-x64.txt', 'SHA256SUMS-Linux-ARM64.txt'}
    for binary in ('tuic-remote', 'tuic-bridge'):
        for target in ('aarch64-apple-darwin', 'aarch64-unknown-linux-gnu',
                       'x86_64-unknown-linux-gnu', 'x86_64-pc-windows-msvc.exe'):
            required.add(f'{binary}-{target}')
    for key in ('darwin-aarch64', 'darwin-aarch64-app'):
        targets[key] = 'TUICommander_aarch64.app.tar.gz'
    for key in ('windows-x86_64', 'windows-x86_64-nsis'):
        targets[key] = f'TUICommander_{version}_x64-setup.exe'
    for arch, image, deb, rpm in (('x86_64', 'amd64', 'amd64', 'x86_64'),
                                  ('aarch64', 'aarch64', 'arm64', 'aarch64')):
        appimage = f'TUICommander_{version}_{image}.AppImage'
        targets.update({f'linux-{arch}': appimage, f'linux-{arch}-appimage': appimage,
                        f'linux-{arch}-deb': f'TUICommander_{version}_{deb}.deb',
                        f'linux-{arch}-rpm': f'TUICommander-{version}-1.{rpm}.rpm'})
    required.update(targets.values())
    required.update(name + '.sig' for name in targets.values())
    for name in required:
        if assets[name]['state'] != 'uploaded' or not assets[name]['size'] or not assets[name]['digest'].startswith('sha256:'):
            raise ValueError(f'not a verified upload: {name}')
    signatures = {}
    for name in set(targets.values()):
        asset = assets[name + '.sig']
        raw = gh('api', '-H', 'Accept: application/octet-stream', f'repos/{repo}/releases/assets/{asset["id"]}')
        if 'sha256:' + hashlib.sha256(raw).hexdigest() != asset['digest']:
            raise ValueError(f'signature digest differs: {name}')
        signatures[name] = raw.decode().strip()
    feed = dict(version=version, notes=f'TUICommander {version}',
                pub_date=datetime.datetime.now(datetime.timezone.utc).isoformat(timespec='seconds'),
                platforms={key: dict(url=f'https://github.com/{repo}/releases/download/v{version}/{name}',
                                     signature=signatures[name]) for key, name in targets.items()})
    with tempfile.TemporaryDirectory(dir=os.environ['RUNNER_TEMP']) as tmp:
        latest = Path(tmp) / 'latest.json'
        latest.write_text(json.dumps(feed, indent=2) + '\n')
        subprocess.run([sys.executable, 'scripts/check-linux-updater.py', str(latest)], check=True)
        sums = Path(tmp) / 'SHA256SUMS'
        checksums = {name: assets[name]['digest'].removeprefix('sha256:') for name in sorted(required)}
        checksums['latest.json'] = hashlib.sha256(latest.read_bytes()).hexdigest()
        sums.write_text(''.join(f'{digest}  {name}\n' for name, digest in sorted(checksums.items())))
        gh('release', 'upload', tag, str(latest), str(sums), '--repo', repo, '--clobber')


if __name__ == '__main__':
    main(*sys.argv[1:])
