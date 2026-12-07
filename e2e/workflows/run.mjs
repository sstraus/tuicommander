#!/usr/bin/env node
// Black-box workflow E2E. Needs a running `make agent-test` instance; see docs/workflows/testing/e2e.md.
import { scenarios as core } from "./scenarios.mjs";
import { devScenarios } from "./scenarios-dev.mjs";
import { http, SOCKET } from "./lib.mjs";
import { disposeAll } from "./cleanup.mjs";

import { releaseScenarios } from './release.mjs';

const scenarios = { ...core, ...devScenarios, ...releaseScenarios };

const only = process.argv.slice(2);
const selected = Object.entries(scenarios).filter(([name]) => !only.length || only.some((o) => name.startsWith(o)));
const unknown = only.filter((o) => !Object.keys(scenarios).some((name) => name.startsWith(o)));
const reps = Number(process.env.WORKFLOW_E2E_REPS ?? 1);
if (unknown.length || !selected.length || !Number.isInteger(reps) || reps <= 0) {
  console.error(`invalid workflow selection/repetitions: selectors=${JSON.stringify(only)} reps=${reps}`);
  process.exit(2);
}
const health = await http("GET", "/health").catch((e) => ({ status: 0, body: String(e) }));
if (health.status !== 200) {
  console.error(`no agent-test instance on ${SOCKET}: ${JSON.stringify(health.body)}\nstart one with: make agent-test`);
  process.exit(2);
}
console.log(`instance ${health.body.build?.sha256?.slice(0, 12)} socket ${SOCKET}`);
let failed = 0;
let executed = 0;
const findings = [];
for (let rep = 0; rep < reps; rep++) {
for (const [name, fn] of selected) {
  executed++;
  const cleanups = []; const notes = [];
  const ctx = { cleanup: (f) => cleanups.push(f), note: (m) => notes.push(m), finding: (m) => findings.push(`${name}: ${m}`) };
  const t0 = Date.now();
  let scenarioFailed = false;
  try {
    await fn(ctx);

  } catch (e) {
    scenarioFailed = true;
    failed++;
    console.log(`FAIL ${name}\n  ${e.stack?.split("\n").slice(0, 30).join("\n  ")}`);
  }
  for (const n of notes) console.log(`  note: ${n}`);
  try { await disposeAll(cleanups); }
  catch (error) {
    failed++;
    console.log(`FAIL ${name} cleanup: ${error}`);
    continue;
  }
  if (!scenarioFailed) console.log(`PASS ${name} (${Date.now() - t0} ms)`);
}
}
for (const f of findings) console.log(`FINDING ${f}`);
process.exit(!executed || failed ? 1 : 0);
