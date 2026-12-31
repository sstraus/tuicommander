#!/usr/bin/env python3
"""Verify a staged headless artifact without starting an actual delivery run.

Usage: python3 -B scripts/workflow-e2e/plan_delivery_package.py DAEMON BRIDGE
Uses an isolated Unix socket and fixture repository; no provider/model calls.
"""
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from urllib.parse import urlencode
import uuid

from client import UnixHTTP
from mail_headless import Mcp, eventually, health


ROOT = Path(__file__).resolve().parents[2]
RESOURCES = Path('resources/workflow-scripts/plan-delivery')
STEPS = {'implement', 'verify', 'review', 'deliver'}


def invoke(socket, project, action, **fields):
    payload = json.dumps(dict(action=action, **fields))
    with closing(UnixHTTP(socket, timeout=5)) as conn:
        conn.request('POST', '/workflows/neutral/action?' + urlencode({'path': project}),
                     payload, {'Content-Type': 'application/json'})
        response = conn.getresponse()
        return response.status, json.load(response)


def exercise(socket, project, sources, staged_scripts=None):
    def delivery():
        # Installation happens before story lookup. The intentionally absent
        # story proves the install boundary without dispatching any script.
        status, reply = invoke(socket, project, 'start_delivery', story='not-a-story', key='package',
                               verify_command=['git', 'diff', '--check', 'HEAD'])
        assert status >= 400 and 'error' in reply, (status, reply)
        return reply['error']

    def scripts():
        status, reply = invoke(socket, project, 'catalog')
        assert status == 200, (status, reply)
        return {activity['id']['name']: activity['target']['invocation']['script'].encode('utf-8')
                for activity in reply['value']['activities']
                if activity['id']['namespace'] == 'delivery' and activity['id']['name'] in STEPS
                and activity['id']['version'] == 1}

    if staged_scripts:
        missing = staged_scripts / 'deliver.py'
        missing.unlink()
        error = delivery()
        assert 'read plan delivery resource' in error and 'deliver.py' in error, error
        assert not scripts(), 'partial package saved operations'
        missing.write_bytes(b'raise SystemExit(1)\n')
        error = delivery()
        assert 'deliver.py' in error and 'pinned version 1 source' in error, error
        assert not scripts(), 'corrupt package saved operations'
        missing.write_bytes(sources['deliver'])
    error = delivery()
    assert 'story' in error.lower() and 'plan delivery resource' not in error, error
    assert scripts() == sources, 'saved descriptor scripts differ from package bytes'
    if staged_scripts:
        # Keep the package directory present so the legacy fallback cannot
        # mask an accidental resource re-read for an existing publication.
        (staged_scripts / 'deliver.py').unlink()
        assert delivery() == error
        assert scripts() == sources
        shutil.rmtree(staged_scripts)


def run(daemon, bridge, root):
    subprocess.run([sys.executable, ROOT / 'scripts/workflow-e2e/stage-headless-package.py', daemon, bridge,
                    root / 'package'], check=True)
    package = root / 'package'
    daemon = package / 'tuic-remote'
    staged_scripts = package / RESOURCES
    sources = {name: (ROOT / 'src-tauri' / RESOURCES / f'{name}.py').read_bytes() for name in STEPS}
    assert {path.name for path in staged_scripts.iterdir()} == {f'{name}.py' for name in STEPS}
    assert all((staged_scripts / f'{name}.py').read_bytes() == source for name, source in sources.items())
    project_directories = [root / 'packaged-project', root / 'bare-project']
    home = root / 'home'
    home.mkdir()
    instance = 'delivery-package-' + uuid.uuid4().hex[:12]
    socket = 'tuic-mcp-' + hashlib.sha256(instance.encode()).hexdigest()[:16] + '.sock'
    credentials = root / 'credentials.json'
    credentials.write_text('{}', encoding='utf-8')
    env = dict(HOME=str(home), XDG_CONFIG_HOME=str(home / '.config'),
               XDG_CACHE_HOME=str(home / '.cache'), XDG_DATA_HOME=str(home / '.local' / 'share'),
               TMPDIR='.', PATH=f'{root}:/usr/bin:/bin', TUIC_PORT='0', GIT_CONFIG_NOSYSTEM='1')
    for name in ('tailscale', 'gh', 'ego'):
        stub = root / name
        stub.write_text('#!/bin/sh\nexit 97\n', encoding='utf-8')
        stub.chmod(0o700)
    for project in project_directories:
        subprocess.run(['git', 'init', '-q', str(project)], env=env, check=True)
        subprocess.run(['git', '-C', str(project), '-c', 'user.name=Fixture', '-c',
                        'user.email=fixture@localhost', 'commit', '-qm', 'seed', '--allow-empty'],
                       env=env, check=True)
    log_path = root / 'daemon.log'
    with log_path.open('w') as log:
        process = subprocess.Popen([daemon, '--instance', instance, '--bind', '127.0.0.1',
                                    '--no-agent-configs', '--no-automations', '--credential-file', credentials],
                                   cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT)
        try:
            def ready():
                assert process.poll() is None, f'daemon exited {process.returncode}'
                try:
                    return health(str(root / socket))
                except (FileNotFoundError, ConnectionRefusedError):
                    return None

            endpoint = str(root / socket)
            identity = eventually(ready, 'staged daemon Unix socket', seconds=30)
            with daemon.open('rb') as executable:
                assert identity['build']['sha256'] == hashlib.file_digest(executable, 'sha256').hexdigest()
            admin = Mcp(endpoint)
            for project in project_directories:
                admin.tool('repo', action='add', path=str(project))
            exercise(endpoint, project_directories[0], sources, staged_scripts)
            exercise(endpoint, project_directories[1], sources)
        except BaseException:
            print(log_path.read_text(errors='replace')[-12000:], file=sys.stderr)
            raise
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=10)
    print('PASS: staged daemon rejects missing/corrupt resources before writes, pins v1 bytes, '
          'reopens without the package, and still supports a bare install')


if __name__ == '__main__':
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    temp_base = os.environ.get('TUIC_TEST_HOST_TMPDIR') or tempfile.gettempdir()
    with tempfile.TemporaryDirectory(prefix='dp-', dir=temp_base) as path:
        run(*(Path(arg).resolve(strict=True) for arg in sys.argv[1:]), Path(path).resolve())
