import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { installReleaseWorkflow, releaseWorkflow } from '../../scripts/release-workflow.mjs';
import { makeBoundRepo, neutral, neutralRaw, waitFor } from './lib.mjs';

const root = fileURLToPath(new URL('../..', import.meta.url));
// The release implementation lives outside this repository; callers supply it explicitly.
const tool = process.env.WF_E2E_RELEASE_TOOL;
const branch = 'fix/release-2.0.1-public';
const version = '2.0.1';

async function fixture(ctx) {
  assert.ok(tool && existsSync(tool), 'set WF_E2E_RELEASE_TOOL to the release snapshot tool');
  const repo = await makeBoundRepo('release');
  ctx.cleanup(repo.cleanup);
  const git = (...args) => execFileSync('git', args, { cwd: repo.path, env: { ...process.env, GIT_ALLOW_PROTOCOL: 'file' }, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim();
  const publicRepo = join(repo.path, '.git', 'public.git');
  const fixturePath = join(repo.path, '.git', 'bin');
  git('config', 'commit.gpgsign', 'false');
  git('init', '--bare', publicRepo);
  git('remote', 'add', 'origin', publicRepo);
  git('push', 'origin', 'main');
  mkdirSync(fixturePath);
  for (const directory of ['scripts', 'src-tauri', 'stories', '.github/workflows']) mkdirSync(join(repo.path, directory), { recursive: true });
  for (const name of ['release-workflow-step.py', 'publish-snapshot.py']) copyFileSync(join(root, 'scripts', name), join(repo.path, 'scripts', name));
  writeFileSync(join(repo.path, '.github/workflows/ci.yml'), 'on: [push]\njobs: {}\n');
  writeFileSync(join(repo.path, 'src-tauri/tauri.conf.json'), JSON.stringify({ version }));
  writeFileSync(join(repo.path, 'stories/private.md'), 'Private release work\n');
  git('add', 'src-tauri/tauri.conf.json', '.github/workflows/ci.yml');
  git('commit', '-m', 'release: tuicommander 2.0.1', '-m', 'Fixes: Preserve saved preferences');
  const commit = git('rev-parse', 'HEAD');
  git('push', 'origin', `${commit}:refs/heads/${branch}`);
  writeFileSync(join(fixturePath, 'gh'), `#!/usr/bin/env python3
import json, pathlib, subprocess, sys
assert len(sys.argv) == 3 and sys.argv[1] == 'api', sys.argv
path = sys.argv[2]
def git(repo, *args):
    return subprocess.check_output(['git','--git-dir',repo,*args], text=True).strip()
root = 'repos/sstraus/tuicommander'
branch = ${JSON.stringify(branch)}
if path == root + '/git/ref/heads/' + branch:
    value = dict(object=dict(type='commit', sha=git(${JSON.stringify(publicRepo)}, 'rev-parse', 'refs/heads/'+branch)))
elif path.startswith(root + '/actions/workflows/ci.yml/runs?'):
    sha = path.split('head_sha=')[1].split('&')[0]
    conclusion = pathlib.Path(${JSON.stringify(join(repo.path, '.git', 'ci-result'))}).read_text().strip()
    value = dict(workflow_runs=[dict(id=93, head_sha=sha, head_branch=branch, head_repository=dict(full_name='sstraus/tuicommander'), event='push', path='.github/workflows/ci.yml', status='completed', conclusion=conclusion)])
elif path == 'repos/sstraus/tuicommander/git/ref/tags/v2.0.1':
    value = dict(object=dict(type='commit', sha=git(${JSON.stringify(publicRepo)}, 'rev-parse', 'refs/tags/v2.0.1')))
elif path == 'repos/sstraus/tuicommander/releases/tags/v2.0.1':
    names = ['latest.json', 'TUICommander_2.0.1_aarch64.dmg', 'TUICommander_aarch64.app.tar.gz',
             'TUICommander_2.0.1_x64-setup.exe', 'TUICommander_2.0.1_amd64.deb', 'TUICommander_2.0.1_arm64.deb',
             'TUICommander_2.0.1_amd64.AppImage', 'TUICommander_2.0.1_aarch64.AppImage',
             'TUICommander-2.0.1-1.x86_64.rpm', 'TUICommander-2.0.1-1.aarch64.rpm']
    names += ['tuic-remote-x86_64-unknown-linux-gnu', 'tuic-bridge-x86_64-unknown-linux-gnu',
              'tuic-remote-aarch64-unknown-linux-gnu', 'tuic-bridge-aarch64-unknown-linux-gnu',
              'tuic-remote-x86_64-pc-windows-msvc.exe', 'tuic-bridge-x86_64-pc-windows-msvc.exe',
              'tuic-remote-aarch64-apple-darwin', 'tuic-bridge-aarch64-apple-darwin']
    value = dict(tag_name='v2.0.1', draft=False, prerelease=False, assets=[dict(name=n, state='uploaded', size=100) for n in names])
else:
    raise SystemExit('unexpected fixture endpoint: ' + path)
print(json.dumps(value))
`, { mode: 0o700 });
  const diagnostics = join(repo.path, '.git', 'release-stderr');
  const adapter = join(fixturePath, 'diagnostics.py');
  writeFileSync(adapter, `import subprocess, sys\nwith open(${JSON.stringify(diagnostics)}, 'ab') as errors:\n    sys.exit(subprocess.call([sys.executable, 'scripts/release-workflow-step.py', *sys.argv[1:]], stderr=errors))\n`);
  const call = action => neutral(repo.path, action);
  const pub = await installReleaseWorkflow(call, releaseWorkflow(repo.path, tool, { fixturePath, adapter }));
  const { project, id, revision } = pub;
  const run = (await call({ action: 'start', request: {
    publication: { project, id, revision }, request_id: 'release-e2e', inputs: { version, commit, branch }, subject: null,
    limits: { max_activations: 30, max_concurrency: 1, max_duration_ms: 180000 },
  } })).value.snapshot.run.id;
  const inspect = async () => (await call({ action: 'inspect', run_id: run, after_sequence: 0, limit: 500 })).value.snapshot;
  const terminal = () => waitFor('release terminal', async () => {
    const snapshot = await inspect();
    return snapshot.status.type !== 'running' ? snapshot : null;
  });
  async function question(text) {
    return waitFor(text, async () => {
      const snapshot = await inspect();
      if (snapshot.status.type !== 'running') throw new Error(JSON.stringify(snapshot.status));
      const effect = Object.values(snapshot.effects).find(e => e.question?.text?.includes(text) || e.question?.title?.includes(text));
      return effect ? { snapshot, effect } : null;
    });
  }
  function answer({ snapshot, effect }, command_id, approved = true) {
    return { action: 'answer', run_id: run, expected_sequence: snapshot.sequence, key: effect.key, revision: effect.question.revision, command_id, approved };
  }
  return { repo, git, call, terminal, question, answer,
    diagnostic: () => existsSync(diagnostics) ? readFileSync(diagnostics, 'utf8') : '',
    ci: value => writeFileSync(join(repo.path, '.git', 'ci-result'), value),
    publicRef: ref => git('ls-remote', 'origin', ref),
    commit,
  };
}

export const releaseScenarios = {
  async 'release e2e: verified personal snapshot needs no separate tag approval'(ctx) {
    const f = await fixture(ctx);
    const ci = await f.question('GitHub Actions push CI');
    const candidate = f.commit;
    assert.match(ci.effect.question.text ?? ci.effect.question.title, /Preserve saved preferences/);
    assert.equal(f.publicRef('refs/tags/v2.0.1'), '');
    f.ci('success');
    const stale = await neutralRaw(f.repo.path, { ...f.answer(ci, 'stale'), expected_sequence: 0 });
    assert.ok(stale.status >= 400);
    // Public main must equal the CI-green snapshot before the workflow can tag it.
    f.git('push', 'origin', `${candidate}:refs/heads/main`);
    await f.call(f.answer(ci, 'ci-ready'));
    const assets = await f.question('asset inventory');
    assert.equal(f.publicRef('refs/tags/v2.0.1').split(/\s/)[0], candidate);
    await f.call(f.answer(assets, 'assets'));
    const end = await f.terminal();
    assert.deepEqual(end.status, { type: 'completed', outcome: 'released' }, f.diagnostic());
    assert.equal(end.outputs.values.commit, candidate);
    assert.match(end.outputs.values.evidence, /Verified inventory: 18 assets/);
  },
  async 'release e2e: green candidate cannot be tagged while public main differs'(ctx) {
    const f = await fixture(ctx);
    f.ci('success');
    await f.call(f.answer(await f.question('GitHub Actions push CI'), 'ci-ready'));
    assert.equal((await f.terminal()).status.type, 'failed');
    assert.match(f.diagnostic(), /public main must fast-forward/);
    assert.equal(f.publicRef('refs/tags/v2.0.1'), '');
  },
  async 'release e2e: failed public CI cannot reach tagging'(ctx) {
    const f = await fixture(ctx);
    f.ci('failure');
    await f.call(f.answer(await f.question('GitHub Actions push CI'), 'ci-ready'));
    const end = await f.terminal();
    assert.equal(end.status.type, 'failed');
    assert.match(f.diagnostic(), /public push CI is not green/);
    assert.equal(f.publicRef('refs/heads/release/2.0.1'), '');
    assert.equal(f.publicRef('refs/tags/v2.0.1'), '');
  },
};
