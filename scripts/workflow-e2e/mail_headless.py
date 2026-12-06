"""Isolated, model-free public MCP → neutral workflow → managed PTY mail smoke.

Run with `python3 -B scripts/workflow-e2e/mail_headless.py PATH_TO_HEADLESS_BINARY`.
The PTY fixture never reads MCP mail until it receives a submitted notice.
`--managed-child` requires successful scoped reads and ACKs by an ordinary
managed child instead of a root orchestrator.
"""
from contextlib import closing
import hashlib
import json
import os
import re
from pathlib import Path
import shlex
import signal
import subprocess
import sys
import tempfile
import time
import uuid

from client import UnixHTTP


class Mcp:
    def __init__(self, socket, peer=None):
        self.socket = socket
        self.headers = {'Content-Type': 'application/json',
                        'Accept': 'application/json, text/event-stream'}
        if peer:
            self.headers['x-tuic-session'] = peer
        self.number = 0
        response = self.request('initialize', {'protocolVersion': '2025-11-25',
                                'capabilities': {}, 'clientInfo': {'name': 'workflow-mail-smoke', 'version': '1'}})
        assert response['protocolVersion'] == '2025-11-25', response
        assert 'Mcp-Session-Id' in self.headers
        self.request('notifications/initialized', notification=True)

    def request(self, method, params=None, notification=False):
        self.number += 1
        body = {'jsonrpc': '2.0', 'method': method, 'params': params or {}}
        if not notification:
            body['id'] = self.number
        with closing(UnixHTTP(self.socket, timeout=5)) as conn:
            conn.request('POST', '/mcp', json.dumps(body), self.headers)
            response = conn.getresponse()
            raw = response.read().decode()
            assert response.status == (202 if notification else 200), (method, response.status, raw)
            if notification:
                return None
            if session := response.getheader('Mcp-Session-Id'):
                self.headers['Mcp-Session-Id'] = session
            payload = json.loads(next((line[6:] for line in raw.splitlines()
                                       if line.startswith('data: ')), raw))
            assert payload.get('id') == self.number and 'error' not in payload, payload
            return payload['result']

    def tool(self, tool, *, unbound=False, refusal=None, **arguments):
        held = self.headers.pop('Mcp-Session-Id') if unbound else None
        try:
            result = self.request('tools/call', {'name': tool, 'arguments': arguments})
        finally:
            if held:
                self.headers['Mcp-Session-Id'] = held
        value = result.get('structuredContent') or json.loads(result['content'][0]['text'])
        if refusal:
            assert result.get('isError') and value.get('code') == refusal, result
        else:
            assert not result.get('isError') and (not isinstance(value, dict) or 'error' not in value), result
        return value

    def flow(self, action, **fields):
        return self.tool('workflow', action='neutral', input={'action': action, **fields})['value']

    def mail(self, action, subscription='workflow', **fields):
        return self.tool('agent', action=action, subscription_id=subscription, **fields)


def recipient():
    root = Path(os.environ['MAIL_SMOKE_ROOT'])
    os.chdir(root)
    mcp = Mcp(os.environ['MAIL_SMOKE_SOCKET'], os.environ['TUIC_SESSION'])
    managed_child = os.environ.get('MAIL_SMOKE_CHILD') == '1'
    if not managed_child:
        mcp.tool('agent', action='register', orchestrator=True)
    (root / 'recipient.pid').write_text(str(os.getpid()))
    # First subscribe only AFTER delivery, as an agent following the wake would.
    print('\x1b]7770;state=idle\x07', flush=True)
    for line in sys.stdin:
        if 'agent action=inbox subscription_id=workflow' not in line:
            continue
        assert 'agent action=subscribe subscription_id=workflow' in line, line
        assert 'needs clarification' not in line and 'cancelled at step' not in line, line
        if managed_child:
            assert 'filter=workflow' in line, line
        created = mcp.mail('subscribe', **({'filter': 'workflow'} if managed_child else {}))
        assert created['filter'] == ('workflow' if managed_child else 'actionable'), created
        batch = mcp.mail('inbox')
        record = {'peer': os.environ['TUIC_SESSION'], 'notice': line, 'batch': batch}
        assert batch['count'] == 1, batch
        message = batch['messages'][0]
        instruction = re.search(r'workflow with action=(\w+) and input=(\{[^}]+\})', message['content'])
        assert instruction, message
        action, inputs = instruction.groups()
        view = mcp.tool('workflow', action=action, input=json.loads(inputs))['value']
        assert view['snapshot']['run']['id'] == json.loads(inputs)['run_id']
        if 'needs clarification' in message['content']:
            assert len(view['progress']['approvals']) == 1, view['progress']
        else:
            assert view['snapshot']['status']['type'] == 'cancelled', view['snapshot']['status']
        assert mcp.mail('ack', cursor=batch['cursor'])['acknowledged']
        print('\x1b]7770;state=idle\x07', flush=True)
        with (root / 'wakes.jsonl').open('a') as stream:
            stream.write(json.dumps(record) + '\n')


def eventually(check, label, seconds=10):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if value := check():
            return value
        time.sleep(0.05)
    raise AssertionError(f'timed out: {label}')


def health(socket):
    with closing(UnixHTTP(socket, timeout=2)) as conn:
        conn.request('GET', '/health')
        response = conn.getresponse()
        assert response.status == 200
        return json.load(response)


def run(binary, root, managed_child):
    instance = f'mail-smoke-{uuid.uuid4().hex[:12]}'
    socket = 'tuic-mcp-' + hashlib.sha256(instance.encode()).hexdigest()[:16] + '.sock'
    binary_hash = hashlib.file_digest(binary.open('rb'), 'sha256').hexdigest()
    fixture_home = root / 'home'
    fixture_home.mkdir()
    # Use a relative TMPDIR from the isolated daemon cwd so macOS sun_path does
    # not exceed its limit inside a long worktree path. No default socket lookup.
    env = {'HOME': str(fixture_home), 'TMPDIR': '.', 'PATH': f'{root}:/usr/bin:/bin',
           'TUIC_PORT': '0', 'GIT_CONFIG_NOSYSTEM': '1', 'PYTHONDONTWRITEBYTECODE': '1'}
    for name in ('tailscale', 'gh'):
        # Don't contact either local service or ambient credential configuration.
        path = root / name
        path.write_text('#!/bin/sh\nexit 1\n')
        path.chmod(0o700)
    stub = root / 'recipient'
    stub.write_text('#!/bin/sh\nexec ' + shlex.join([sys.executable, '-B', str(Path(__file__).resolve()), '--recipient']) + '\n')
    stub.chmod(0o700)
    project = root / 'repo'
    subprocess.run(['git', 'init', '-q', str(project)], env=env, check=True)
    subprocess.run(['git', '-C', str(project), '-c', 'user.name=Mail Smoke', '-c',
                    'user.email=smoke@localhost', 'commit', '-qm', 'seed', '--allow-empty'], env=env, check=True)

    def git(*args):
        return subprocess.check_output(['git', '-C', str(project), *args], env=env, text=True).strip()

    def start_daemon(log):
        proc = subprocess.Popen([binary, '--instance', instance, '--bind', '127.0.0.1',
                                 '--no-agent-configs', '--no-automations'], cwd=root, env=env,
                                stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        return proc

    def ready(proc):
        def check():
            assert proc.poll() is None, f'daemon exited {proc.returncode}'
            try:
                return health(socket)
            except OSError:
                return None
        result = eventually(check, 'named health socket')
        assert Path(result['socket_path']).resolve() == (root / socket).resolve(), result
        assert result['build']['sha256'] == binary_hash, result
        return Mcp(socket)

    def stop(daemon):
        if daemon.poll() is None:
            os.killpg(daemon.pid, signal.SIGTERM)
            try:
                assert daemon.wait(timeout=10) == 0
            except subprocess.TimeoutExpired:
                os.killpg(daemon.pid, signal.SIGKILL)
                daemon.wait(timeout=5)
                raise

    def exited(pid):
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return True
        return False

    with (root / 'daemon.log').open('w') as log:
        daemon = start_daemon(log)
        try:
            admin = ready(daemon)
            admin.tool('repo', action='add', path=str(project))
            args = dict(action='spawn', binary_path=str(stub), agent_type='ego', cwd=str(project),
                        prompt='Synthetic workflow mail recipient. No model.', keep_open=True,
                        capabilities=['operator'], env={'MAIL_SMOKE_ROOT': str(root), 'MAIL_SMOKE_SOCKET': socket,
                                                       'MAIL_SMOKE_CHILD': str(int(managed_child))})
            # A controller without a caller identity launches the root, not a child
            # of the controller's MCP session. Child mode must have a real parent link.
            if managed_child:
                admin.tool('agent', action='register', orchestrator=True)
            peer = admin.tool('agent', unbound=not managed_child, name='mail-smoke-owner', **args)['session_id']
            other_id = str(uuid.uuid4())
            other = Mcp(socket)
            other.tool('agent', action='register', tuic_session=other_id, orchestrator=True)
            other.mail('subscribe')
            owner = Mcp(socket, peer)
            descriptor = next(item for item in owner.flow('catalog')['activities']
                              if item['id']['name'] == 'operator.wait')
            definition = dict(
                control={'nodes': {'start': {'type': 'start'}, 'work': {'type': 'activity', 'activity': 0},
                                   'done': {'type': 'end', 'outcome': 'done'}},
                         'edges': {'start': {'next': 'work'}, 'work': {'resumed': 'done', 'declined': 'done'}}},
                outputs={'fields': {}}, outcomes=['done'], inputs=descriptor['inputs'], subject=descriptor['subject'],
                instances=[{'descriptor': descriptor['id'], 'config': {}, 'execution_policy': 'native'}],
                input_bindings={'0': {'request': {'source': 'workflow_input', 'field': 'request'}}},
                conditions={}, collections={}, loops={}, forks={}, output_bindings={}, subflows=[])
            draft = owner.flow('create_draft', name='Isolated mail smoke', definition=definition)
            published = owner.flow('publish', id=draft['id'], expected_revision=draft['revision'])
            request = dict(publication={k: published[k] for k in ('project', 'id', 'revision')},
                           request_id='mail-smoke', inputs={'request': {'source_node': 'work', 'resume_to': 'done',
                               'artifact': {'commit': git('rev-parse', 'HEAD'), 'tree': git('write-tree')},
                               'decision': {'kind': 'resume'}}}, subject={'workspace': {'reference': 'workspace', 'id': str(project)}},
                           limits={'max_activations': 20, 'max_concurrency': 1, 'max_duration_ms': 60_000})
            eventually(lambda: admin.tool('session', action='status', session_id=peer).get('agent_state') == 'idle',
                       'managed recipient idle')
            initial = owner.flow('start', request=request)
            run_id = initial['snapshot']['run']['id']
            wakes = root / 'wakes.jsonl'

            def observe(number, content, sequence=None):
                def read_receipts():
                    lines = wakes.read_text().splitlines() if wakes.exists() else []
                    return lines if len(lines) >= number else None
                lines = eventually(read_receipts, f'PTY receipt {number}')
                assert len(lines) == number, lines
                receipt = json.loads(lines[-1])
                assert receipt['peer'] == peer, receipt
                batch = receipt['batch']
                assert batch['count'] == 1 and batch['missed_count'] == 0, batch
                message = batch['messages'][0]
                prefix = f'tuic-workflow-{run_id}:'
                assert message['id'].startswith(prefix), message
                if sequence is not None:
                    assert message['id'] == f'{prefix}{sequence}', message
                assert message['from_tuic_session'] == 'tuic', message
                assert content in message['content'], message
                return message['id']

            clarification = observe(1, 'needs clarification')
            retry = owner.flow('start', request=request)['snapshot']
            assert retry['run']['id'] == run_id, retry['run']['id']
            eventually(lambda: admin.tool('session', action='status', session_id=peer).get('agent_state') == 'idle',
                       'recipient idle again')
            cancel = dict(run_id=run_id, command_id='mail-smoke-cancel', expected_sequence=retry['sequence'])
            terminal_run = owner.flow('cancel', **cancel)['snapshot']
            terminal = observe(2, 'cancelled', terminal_run['sequence'])
            replay = owner.flow('cancel', **cancel)['snapshot']
            assert replay['sequence'] == terminal_run['sequence']
            assert other.mail('inbox')['count'] == 0
            if managed_child:
                # The PTY fixture never polls or waits for MCP mail: it reads only
                # on submitted wake. Inspect once after replay to verify the ACK.
                assert owner.mail('inbox')['count'] == 0, 'duplicate after exact command retry'
            else:
                assert owner.mail('wait', timeout_ms=500)['timed_out'], 'duplicate after exact command retry'
            assert len(wakes.read_text().splitlines()) == 2
            recipient_pid = int((root / 'recipient.pid').read_text())
            stop(daemon)
            eventually(lambda: exited(recipient_pid), 'owned managed process gone')
            if not managed_child:
                daemon = start_daemon(log)
                reopened = ready(daemon)
                reopened.tool('agent', action='register', tuic_session=peer, orchestrator=True)
                assert reopened.mail('wait', timeout_ms=500)['timed_out'], 'ack cursor or dedup lost across restart'
                reopened.mail('subscribe', 'restart-audit')
                all_mail = reopened.mail('inbox', 'restart-audit')
                assert [m['id'] for m in all_mail['messages']] == [clarification, terminal], all_mail
            print(f'PASS MCP handshake, live PTY clarification and cancellation, exact owner {peer}, '
                  f'no duplicate after retry{" or restart" if not managed_child else ""}: {clarification}, {terminal}')
        except Exception:
            if (root / 'recipient-error').exists():
                print((root / 'recipient-error').read_text(), file=sys.stderr)
            print((root / 'daemon.log').read_text()[-12000:], file=sys.stderr)
            raise
        finally:
            stop(daemon)


if __name__ == '__main__':
    if sys.argv[1:] == ['--recipient']:
        try:
            recipient()
        except Exception:
            import traceback
            (Path(os.environ['MAIL_SMOKE_ROOT']) / 'recipient-error').write_text(traceback.format_exc())
            raise
    else:
        if len(sys.argv) not in (2, 3) or (len(sys.argv) == 3 and sys.argv[2] not in ('--managed-child', '--probe-managed-child')):
            raise SystemExit(__doc__)
        binary = Path(sys.argv[1]).resolve(strict=True)
        worktree = Path(__file__).resolve().parents[2]
        with tempfile.TemporaryDirectory(prefix='.mail-e2e-', dir=worktree) as directory:
            try:
                os.chdir(directory)
                run(binary, Path(directory), len(sys.argv) == 3)
            finally:
                os.chdir(worktree)
