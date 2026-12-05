"""Smoke-test the shipped issue-to-plan template over public MCP (macOS/Linux).

Build once via mbx from src-tauri:
    mbx build --offline --no-default-features --features test-fixtures --bin tuic-remote --bin tuic-acp-fixture-agent
Then from the worktree root (use the paths from mbx's managed target):
    python3 -B scripts/workflow-e2e/issue_to_plan_headless.py PATH_TO_TUIC_REMOTE PATH_TO_ACP_FIXTURE

The managed MCP caller can inspect the clarification but cannot grant consent.
The harness submits the synthetic owner decision through local owner HTTP.
This is headless; it does not verify the desktop Designer or approval UI.
"""
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import shlex
import signal
import subprocess
import sys
import tempfile
import uuid
from urllib.parse import urlencode

from client import UnixHTTP
from mail_headless import Mcp, eventually, health


TEMPLATE = 'github-issue-to-plan'
PROFILE, MODEL, EFFORT = 'issue-smoke-profile', 'fixture-model', 'high'
SOURCE = 'https://github.com/example/fixture/issues/42'
QUESTION = 'Which format and scope should the report export support?'
ANSWER = 'CSV with an ISO date column, excluding archived reports.'
PLAN = 'Add report export and verify the headers and row filtering in tests.'
COMPLETE = 'Export reports\nAdd CSV export with ISO dates. Acceptance: exclude archived reports.'
INCOMPLETE = 'Export reports\nAdd a report export. Format and scope are not specified.'
WORKTREE = Path(__file__).resolve().parents[2]


def write_json(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False) + '\n', encoding='utf-8')


def scenario(project, model_request, issue, status, question):
    # The existing ACP fixture checks the production argv and exact MCP mediation;
    # additionally match the literal prompt so a missing snapshot cannot pass.
    session = str(uuid.uuid4())
    options = [dict(configId=key, name=key, type='select', currentValue=value,
                    options=[dict(value=value, name=value)])
               for key, value in [('model', MODEL), ('effort', EFFORT)]]
    steps = [
        dict(step='expect', method='initialize', capture='init', params=dict(protocolVersion=2)),
        dict(step='respond', to='init', result_file='ego-0.4.23-v2-initialize.json'),
        # ACP v2: no MCP listener is installed at runtime yet (story 3236).
        dict(step='expect', method='session/new', capture='new', forbid_params=['mcpServers']),
        dict(step='respond', to='new', result=dict(sessionId=session, configOptions=options)),
    ]
    for key, value in [('model', MODEL), ('effort', EFFORT)]:
        steps.extend([
            dict(step='expect', method='session/set_config_option', capture=key,
                 params=dict(configId=key, type='id', value=value)),
            dict(step='respond', to=key, result=dict(configOptions=options)),
        ])
    prompt = dict(instructions=model_request['instructions'], context=[*model_request['context'], issue],
                  response='Return exactly one JSON object matching output_schema as raw JSON text: '
                           'no Markdown code fence and no other text', output_schema=model_request['output_schema'])
    # Mirror the wire order for the string-valued ACP prompt: outer object
    # insertion order, output field names sorted by Rust's BTreeMap.
    fields = model_request['output_schema']['fields']
    prompt['output_schema'] = {'fields': {name: {key: fields[name][key] for key in ('value_type', 'required', 'default')}
                                          for name in sorted(fields)}}
    text = json.dumps(prompt, ensure_ascii=False, separators=(',', ':'))
    steps.extend([
        dict(step='expect', method='session/prompt', capture='prompt',
             params=dict(sessionId=session, prompt=[dict(type='text', text=text)])),
        dict(step='notify', method='session/update', params=dict(sessionId=session, update={
            'sessionUpdate': 'state_update', 'state': 'running', 'background': []})),
        dict(step='respond', to='prompt', result=dict(messageId=str(uuid.uuid4()))),
        dict(step='notify', method='session/update', params=dict(sessionId=session, update={
            'sessionUpdate': 'agent_message_chunk', 'messageId': str(uuid.uuid4()),
            'content': dict(type='text', text=json.dumps(dict(status=status, question=question, plan=PLAN))),
        })),
        dict(step='notify', method='session/update', params=dict(sessionId=session, update={
            'sessionUpdate': 'state_update', 'state': 'idle', 'stopReason': 'end_turn', 'background': []})),
        dict(step='await_stdin_eof'),
    ])
    (project / 'scenario.jsonl').write_text(''.join(json.dumps(step) + '\n' for step in steps), encoding='utf-8')


def git(project, env, *argv):
    return subprocess.check_output(['git', '-C', project, *argv], env=env, text=True, timeout=10).strip()


def exercise(owner, project, artifact):
    page = owner.request('tools/list')
    discovered = []
    while True:
        discovered.extend(tool for tool in page['tools'] if tool['name'] == 'workflow')
        cursor = page.get('nextCursor')
        if not cursor:
            break
        page = owner.request('tools/list', {'cursor': cursor})
    assert len(discovered) == 1 and discovered[0]['inputSchema'], discovered
    # tools/list may advertise a compact discovery schema; the calls below
    # verify the real action contract without depending on expanded help text.
    assert '"neutral"' in json.dumps(discovered[0]['inputSchema']), discovered

    templates = owner.flow('templates')
    matches = [item for item in templates if item['key'] == TEMPLATE]
    assert len(matches) == 1, f'expected {TEMPLATE}; found {[item["key"] for item in templates]}'
    template = matches[0]
    definition = template['definition']
    model = definition['instances'][0]['config']['request']
    model.update(profile=PROFILE, model=MODEL, effort=EFFORT)
    draft = owner.flow('create_draft', name=template['name'], editor=template['editor'], definition=definition)
    published = owner.flow('publish', id=draft['id'], expected_revision=draft['revision'])
    publication = {key: published[key] for key in ('id', 'project', 'revision')}
    assert publication['project'] == str(project) and publication['id'] == draft['id'], publication

    def launch(request_id, issue, status, question):
        scenario(project, model, issue, status, question)
        start = owner.flow('start', request=dict(
            publication=publication, request_id=request_id,
            inputs=dict(issue_text=issue, source_url=SOURCE, artifact=artifact),
            subject={'workspace': {'reference': 'workspace', 'id': str(project)}},
            limits=dict(max_activations=20, max_concurrency=1, max_duration_ms=90_000),
        ))
        return start['snapshot']['run']['id']

    def inspect_until(run_id, predicate, label):
        view = None

        def check():
            nonlocal view
            view = owner.flow('inspect', run_id=run_id)
            snap = view['snapshot']
            assert snap['run']['id'] == run_id
            assert {key: snap['publication'][key] for key in publication} == publication
            if predicate(view):
                return view
            assert snap['status']['type'] == 'running', snap['status']
            assert not view['progress']['waiting_on_approval'], view['progress']['approvals']
            return None
        try:
            return eventually(check, label, seconds=25)
        except AssertionError as error:
            last = None if view is None else {key: view['snapshot'][key] for key in ('node', 'status', 'sequence')}
            raise AssertionError(f'{label}: {error}; last inspection: {last}') from error

    def finished(run_id, outcome, values, effect_count):
        view = inspect_until(run_id, lambda v: v['snapshot']['status']['type'] == 'completed', outcome)
        snap = view['snapshot']
        assert snap['status'] == {'type': 'completed', 'outcome': outcome}, snap
        assert not view['progress']['approvals'], view['progress']
        assert len(snap['effects']) == effect_count, snap['effects']
        assert snap['outputs']['values'] == dict(source_url=SOURCE, plan=PLAN, **values), snap['outputs']

    run = launch('issue-smoke-complete', COMPLETE, 'sufficient', '')
    finished(run, 'planned', {}, 1)
    print(f'PASS complete: {run} published revision {publication["revision"]} → planned')

    partial = launch('issue-smoke-clarify', INCOMPLETE, 'needs_clarification', QUESTION)
    assert partial != run
    waiting = inspect_until(partial, lambda v: v['progress']['waiting_on_approval'], 'durable operator wait')
    snap = waiting['snapshot']
    approvals = waiting['progress']['approvals']
    assert snap['node'] == 'clarify' and snap['outputs'] is None and len(approvals) == 1, waiting
    approval, = approvals
    question = approval['question']
    request = approval['operator_request']
    assert question['title'] == QUESTION and request['question'] == QUESTION, approval
    assert request['artifact'] == artifact, request
    consent = dict(action='operator_answer', run_id=partial, command_id='issue-smoke-answer',
                   expected_sequence=snap['sequence'], key=approval['key'], revision=question['revision'],
                   answer=dict(request=request, accept=True, reason=ANSWER))
    rejected = owner.request('tools/call', {'name': 'workflow', 'arguments': {'action': 'neutral', 'input': consent}})
    assert rejected.get('isError') and 'operator consent requires authenticated human owner' in json.dumps(rejected), rejected
    # Local IPC owner HTTP uses the same service as the Desktop approval panel.
    # Do not grant owner authority to an MCP agent to make the test pass.
    with closing(UnixHTTP(owner.socket, timeout=5)) as client:
        client.request('POST', '/workflows/neutral/action?' + urlencode({'path': project}),
                       json.dumps(consent), {'Content-Type': 'application/json'})
        response = client.getresponse()
        reply = json.load(response)
        assert response.status == 200 and 'error' not in reply, (response.status, reply)
    finished(partial, 'planned_with_clarification', {'clarification': ANSWER}, 2)
    print(f'PASS clarification: {partial} paused → accepted answer → planned_with_clarification')


def run(binary, fixture, root):
    instance = f'issue-smoke-{uuid.uuid4().hex[:12]}'
    socket = 'tuic-mcp-' + hashlib.sha256(instance.encode()).hexdigest()[:16] + '.sock'
    with binary.open('rb') as stream:
        binary_hash = hashlib.file_digest(stream, 'sha256').hexdigest()
    home = root / 'home'
    # Match macOS/Linux platform paths, with no ambient config or credentials.
    base = home / 'Library' / 'Application Support' if sys.platform == 'darwin' else home / '.config'
    config_dir = base / 'com.tuic.commander' / 'instances' / instance
    config_dir.mkdir(parents=True)
    acp_log = root / 'acp.stderr'
    shim = root / 'acp-fixture'
    shim.write_text(f'#!/bin/sh\nexec {shlex.quote(str(fixture))} "$@" 2>>{shlex.quote(str(acp_log))}\n')
    shim.chmod(0o700)
    write_json(config_dir / 'config.json', dict(ego_executable=str(shim), ego_profile=PROFILE))
    credentials = root / 'credentials.json'
    write_json(credentials, {})
    env = dict(HOME=str(home), XDG_CONFIG_HOME=str(base), XDG_CACHE_HOME=str(home / '.cache'),
               XDG_DATA_HOME=str(home / '.local' / 'share'), TMPDIR='.', PATH=f'{root}:/usr/bin:/bin',
               TUIC_PORT='0', GIT_CONFIG_NOSYSTEM='1', PYTHONDONTWRITEBYTECODE='1')
    for name in ('tailscale', 'gh'):
        path = root / name
        path.write_text('#!/bin/sh\nexit 1\n')
        path.chmod(0o700)
    peer_stub = root / 'recipient'
    peer_stub.write_text('#!/bin/sh\nprintf "\\033]7770;state=idle\\007"\nwhile IFS= read -r line; do :; done\n')
    peer_stub.chmod(0o700)
    project = root / 'repo'
    project.mkdir()
    git(project, env, 'init', '-q')
    git(project, env, '-c', 'user.name=Issue Smoke', '-c', 'user.email=issue-smoke@localhost',
        'commit', '-qm', 'synthetic seed', '--allow-empty')
    artifact = dict(commit=git(project, env, 'rev-parse', 'HEAD'), tree=git(project, env, 'rev-parse', 'HEAD^{tree}'))
    (project / '.git' / 'info' / 'exclude').write_text(
        '/expected-profile.txt\n/expected-mediated\n/ego-0.4.23-v2-initialize.json\n/scenario.jsonl\n')
    (project / 'expected-profile.txt').write_text(PROFILE)
    (project / 'expected-mediated').touch()
    init = WORKTREE / 'src-tauri/tests/fixtures/acp/ego-0.4.23-v2-initialize.json'
    (project / init.name).write_bytes(init.read_bytes())

    log_path = root / 'daemon.log'
    with log_path.open('w') as log:
        daemon = subprocess.Popen([binary, '--instance', instance, '--bind', '127.0.0.1',
                                   '--no-agent-configs', '--no-automations', '--credential-file', credentials],
                                  cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            def ready():
                assert daemon.poll() is None, f'headless daemon exited {daemon.returncode}'
                try:
                    return health(socket)
                except OSError:
                    return None

            identity = eventually(ready, 'isolated instance socket')
            assert Path(identity['socket_path']).resolve() == root / socket, identity
            assert identity['build']['sha256'] == binary_hash, identity
            admin = Mcp(socket)
            admin.tool('repo', action='add', path=str(project))
            peer = admin.tool('agent', action='spawn', unbound=True, name='issue-smoke-owner',
                              binary_path=str(peer_stub), agent_type='ego', cwd=str(project),
                              prompt='Synthetic issue-to-plan MCP owner; no model.', keep_open=True,
                              capabilities=['operator'])['session_id']
            exercise(Mcp(socket, peer), project, artifact)
        except BaseException:
            print(log_path.read_text(errors='replace')[-12000:], file=sys.stderr)
            if acp_log.exists():
                print(acp_log.read_text(errors='replace')[-6000:], file=sys.stderr)
            raise
        finally:
            if daemon.poll() is None:
                os.killpg(daemon.pid, signal.SIGTERM)
                try:
                    daemon.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    os.killpg(daemon.pid, signal.SIGKILL)
                    daemon.wait(timeout=5)
                    raise
            assert daemon.returncode == 0 or sys.exc_info()[0], f'daemon exited {daemon.returncode}'


if __name__ == '__main__':
    if sys.platform != 'darwin' and not sys.platform.startswith('linux'):
        raise SystemExit('This smoke uses a Unix-domain socket on macOS/Linux.')
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    remote, acp = (Path(arg).resolve(strict=True) for arg in sys.argv[1:])
    previous = Path.cwd()
    # Relative TMPDIR + cwd keeps the length under the Unix socket limit.
    with tempfile.TemporaryDirectory(prefix='.issue-e2e-', dir=WORKTREE) as directory:
        try:
            os.chdir(directory)
            run(remote, acp, Path(directory))
        finally:
            os.chdir(previous)
