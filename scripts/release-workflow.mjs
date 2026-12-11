// Install an explicit, project-owned graph in the existing Workflow Designer.
import http from 'node:http';
import { realpathSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const field = { value_type: 'string', required: true, default: null };
const schema = (...names) => ({ fields: Object.fromEntries(names.map(name => [name, field])) });
const constant = value => ({ source: 'constant', value });
const input = field => ({ source: 'workflow_input', field });
const output = (activity, field) => ({ source: 'activity_output', activity, field });
const approval = { namespace: 'inbox', name: 'approval', version: 1 };

export function releaseWorkflow(project, tool, { adapter = join(project, 'scripts/release-workflow-step.py'), fixturePath } = {}) {
  const operations = [];
  const instances = [];
  const input_bindings = {};
  const nodes = { start: { type: 'start' } };
  const edges = {};
  let previous = 'start', outcome = 'next';
  function append(name, descriptor, bindings, nextOutcome) {
    const activity = instances.length;
    instances.push({ descriptor, config: {}, execution_policy: 'local' });
    input_bindings[activity] = bindings;
    nodes[name] = { type: 'activity', activity };
    edges[previous] = { [outcome]: name };
    previous = name;
    outcome = nextOutcome;
    return activity;
  }
  function script(phase, bindings, outputs, mutation = false) {
    const id = { namespace: 'tuic_public_release', name: phase, version: 1 };
    const policy = {
      version: 1, timeout_secs: 150, input_bytes: 65536, stdout_bytes: 32768, stderr_bytes: 16384,
      artifact_limit: 0, resources: mutation ? [`release:${project}`] : [],
      hold_resources_for_run: mutation, environment_refs: {}, secret_refs: {}, mutation,
      retry: 'never', output: { type: 'structured' }, reconciliation: mutation
        ? { type: 'manual', procedure: 'Inspect the original Git ref, CI run or tag before starting any new release action.' }
        : { type: 'read_only' },
    };
    const body = `import os,sys\n${fixturePath ? `os.environ['PATH']=${JSON.stringify(fixturePath)}+os.pathsep+os.environ['PATH']\nos.environ['GIT_ALLOW_PROTOCOL']='file'\n` : ''}os.execv(sys.executable,[sys.executable,${JSON.stringify(adapter)},${JSON.stringify(phase)},${JSON.stringify(tool)}])`;
    operations.push({ id, purpose: `TUICommander release: ${phase}`, handler: { name: 'host.script', version: 1 },
      target: { type: 'script', invocation: { type: 'shell', program: 'python3', script: body, version: 1 } },
      config: { fields: { script: { value_type: 'object', required: true, default: policy } } },
      inputs: schema(...Object.keys(bindings)), subject: null, outputs: schema(...outputs),
      outcomes: ['ok'], required_capabilities: [], execution_policies: ['local'] });
    return append(phase, id, bindings, 'ok');
  }
  function ask(name, text, evidence) {
    append(name, approval, { text: constant(text), details: output(evidence, 'evidence') }, 'complete');
  }
  const version = input('version');
  const commit = input('commit');
  const candidate = { version, commit, branch: input('branch') };
  const inspected = script('inspect', candidate, ['tree', 'evidence']);
  ask('wait_ci', 'Wait for GitHub Actions push CI to pass, then fast-forward public main to this exact candidate before continuing. Continue only when both checks are complete.', inspected);
  script('verify', candidate, ['evidence']);
  const tagged = script('tag', candidate, ['evidence'], true);
  ask('wait_assets', 'Wait for the tag-triggered Release workflow to succeed and complete the signature and platform checks in the runbook, then verify the published asset inventory.', tagged);
  const assets = script('assets', { version, commit }, ['evidence']);
  nodes.done = { type: 'end', outcome: 'released' };
  edges[previous] = { [outcome]: 'done' };
  return { operations, definition: {
    control: { nodes, edges }, inputs: schema('version', 'commit', 'branch'), outputs: schema('commit', 'tree', 'evidence'),
    output_bindings: { commit, tree: output(inspected, 'tree'), evidence: output(assets, 'evidence') },
    outcomes: ['released'], instances, input_bindings, subject: null, collections: {}, conditions: {}, loops: {}, forks: {}, subflows: [],
  } };
}

export async function installReleaseWorkflow(call, graph) {
  const name = 'TUICommander release';
  const { value: drafts } = await call({ action: 'list_drafts' });
  const matches = drafts.filter(draft => draft.name === name);
  if (matches.length > 1) throw new Error('multiple release drafts; select the intended draft before installing');
  const { value: { activities: existing } } = await call({ action: 'catalog' });
  for (const descriptor of graph.operations) {
    const saved = existing.find(item => item.id.namespace === descriptor.id.namespace
      && item.id.name === descriptor.id.name && item.id.version === descriptor.id.version);
    if (!saved) await call({ action: 'save_operation', expected_version: 0, descriptor });
  }
  const validated = await call({ action: 'validate', definition: graph.definition });
  if (!validated.value.valid) throw new Error(JSON.stringify(validated.value.diagnostics));
  const { value: draft } = await call(matches[0]
    ? { action: 'update_draft', id: matches[0].id, expected_revision: matches[0].revision, name, definition: graph.definition }
    : { action: 'create_draft', name, definition: graph.definition });
  return (await call({ action: 'publish', id: draft.id, expected_revision: draft.revision })).value;
}

async function main() {
  const [socket, projectArg, toolArg] = process.argv.slice(2);
  if (!socket || !projectArg || !toolArg) throw new Error('usage: node scripts/release-workflow.mjs <local-unix-socket> <project> <shared-snapshot.py>');
  const project = realpathSync(projectArg), tool = realpathSync(toolArg);
  const scriptDir = dirname(fileURLToPath(import.meta.url));
  if (scriptDir !== join(project, 'scripts')) throw new Error('install from the target project checkout');
  readFileSync(join(project, 'scripts/release-workflow-step.py'));
  const call = action => new Promise((done, fail) => {
    const payload = JSON.stringify(action);
    const request = http.request({ socketPath: socket, method: 'POST',
      path: `/workflows/neutral/action?path=${encodeURIComponent(project)}`,
      headers: { 'content-type': 'application/json', 'content-length': Buffer.byteLength(payload) } }, response => {
      let body = '';
      response.setEncoding('utf8');
      response.on('data', chunk => { body += chunk; });
      response.on('end', () => {
        if (response.statusCode >= 300) return fail(new Error(`${action.action}: ${body}`));
        try { done(JSON.parse(body)); } catch (error) { fail(error); }
      });
    });
    request.setTimeout(30000, () => request.destroy(new Error('workflow request timed out')));
    request.on('error', fail);
    request.end(payload);
  });
  console.log(JSON.stringify(await installReleaseWorkflow(call, releaseWorkflow(project, tool))));
}
if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch(error => { console.error(error.message); process.exitCode = 1; });
}
