// Native scroll anchoring is not implemented by DOM test environments.
// Run against a fresh, running `make agent-test AGENT_TEST_INSTANCE=agent-test-inbox`:
// AGENT_TEST_INSTANCE=agent-test-inbox scripts/with-test-tmp.sh node e2e/inbox-panel.mjs
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { test } from "node:test";
import { disposeAll } from "./workflows/cleanup.mjs";
import { http, makeRepo, Mcp, waitFor } from "./workflows/lib.mjs";

assert.match(process.env.AGENT_TEST_INSTANCE ?? "", /^agent-test-[\w-]+$/);

async function evaluate(script) {
  const tag = randomUUID();
  const sent = await http("POST", "/debug/invoke_js", {
    script: `try { return {tag:${JSON.stringify(tag)},value:await(async()=>{${script}})()}; }
      catch(error) { return {tag:${JSON.stringify(tag)},error:String(error)}; }`,
  });
  assert.equal(sent.body.ok, true, JSON.stringify(sent));
  const result = await waitFor("native Inbox evaluation", async () => {
    const logs = await http("GET", "/logs?source=eval_js&limit=100");
    for (const log of logs.body) {
      try {
        const value = JSON.parse(log.message);
        if (value.tag === tag) return value;
      } catch { /* Other evaluations can include diagnostic text. */ }
    }
  }, { timeoutMs: 20000 });
  assert.equal(result.error, undefined, result.error);
  return result.value;
}

// Catches refresh notices moving the viewport and failed remotes disappearing
// during retries, which also resets their first-seen time and DOM identity.
test("unchanged Inbox refreshes and retries preserve row identity, order and native scroll", { timeout: 60000 }, async () => {
  const repo = makeRepo("inbox-refresh");
  const name = `Inbox refresh ${randomUUID()}`;
  const connection = {
    id: randomUUID(), name,
    transport: { type: "Direct", url: "" },
    auth_username: "fixture", enabled: true,
  };
  const server = createServer((_req, res) => {
    // Reproduce the recorded 503 failure, with time to observe Connecting.
    setTimeout(() => { res.writeHead(503); res.end("isolated unavailable source"); }, 600);
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  connection.transport.url = `http://127.0.0.1:${server.address().port}`;
  let session;
  try {
    const created = await http("POST", "/sessions", { cwd: repo.path, shell: "/bin/sh" });
    assert.equal(created.status, 201, JSON.stringify(created));
    session = created.body.session_id;
    for (let i = 0; i < 60; i++) {
      const report = await http("POST", `/progress/report?path=${encodeURIComponent(repo.path)}`, {
        type: "done", text: `${name} result ${i}`,
      });
      assert.equal(report.status, 200, JSON.stringify(report));
    }
    const saved = await http("PUT", "/config/remote-connections", { base: null, connection });
    assert.equal(saved.status, 200, JSON.stringify(saved));
    // An actual failing connect starts the real supervisor and retry schedule.
    const failed = await http("POST", `/config/remote-connections/${connection.id}/connect`);
    assert.ok(failed.status >= 400, JSON.stringify(failed));
    await evaluate(`if (!document.querySelector('#inbox-panel')) document.querySelector('[title="Open the Inbox"]').click();`);
    await waitFor("populated, settled Inbox", () => evaluate(`
      const panel=document.querySelector('#inbox-panel');
      return panel?.querySelector('[aria-busy]')?.getAttribute('aria-busy')==='false'
        && [...panel.querySelectorAll('[data-section]')].filter(row=>row.textContent.includes(${JSON.stringify(name)})).length===61;
    `));
    const snapshots = await evaluate(`
      const panel=document.querySelector('#inbox-panel');
      const body=panel.querySelector('[aria-busy]');
      body.scrollTop=500;
      const identities=new WeakMap(); let next=0;
      const snapshots=[];
      const sample=()=>{
        const rows=[...panel.querySelectorAll('[data-section]')];
        snapshots.push({
          busy:body.getAttribute('aria-busy'), scroll:body.scrollTop,
          loading:panel.textContent.includes('Loading Inbox'),
          alert:panel.querySelector('[role="alert"]')?.textContent ?? null,
          rows:rows.map(row=>{
            if(!identities.has(row)) identities.set(row,++next);
            return identities.get(row);
          }),
          firstSeen:rows.find(row=>row.textContent.includes(${JSON.stringify(name)}) && row.dataset.section==='answer')
            ?.querySelector('[title^="First seen:"]')?.title ?? null,
        });
      };
      const observer=new MutationObserver(sample);
      observer.observe(panel,{subtree:true,childList:true,attributes:true,characterData:true});
      try {
        sample();
        const reconnect=window.__TAURI__.core.invoke('connect_remote_connection', {id:${JSON.stringify(connection.id)}}).catch(()=>undefined);
        for(let i=0;i<8;i++) {
          await window.__TAURI__.event.emit('boss-attention-changed',{});
          await new Promise(resolve=>setTimeout(resolve,700));
          sample();
        }
        await reconnect;
        return snapshots;
      } finally { observer.disconnect(); }
    `);
    if (process.env.INBOX_E2E_EVIDENCE) writeFileSync(process.env.INBOX_E2E_EVIDENCE, JSON.stringify(snapshots, null, 2));
    assert.equal(snapshots[0].scroll, 500, "setup must produce a real scrolled viewport");
    assert.ok(snapshots[0].firstSeen, "setup must include the failed remote row");
    assert.ok(snapshots.length >= 9);
    for (const snapshot of snapshots) {
      assert.deepEqual(snapshot, snapshots[0], "a refresh changed the rendered rows or viewport");
    }
    // Stability must not freeze real additions or retain a disabled connection.
    const updated = await http("POST", `/progress/report?path=${encodeURIComponent(repo.path)}`, {
      type: "done", text: `${name} new result`,
    });
    assert.equal(updated.status, 200);
    const disabled = await http("PUT", "/config/remote-connections", { base: connection, connection: { ...connection, enabled: false } });
    assert.equal(disabled.status, 200, JSON.stringify(disabled));
    await waitFor("new result and disabled remote projection", () => evaluate(`
      const rows=[...document.querySelectorAll('#inbox-panel [data-section]')];
      return rows.some(row=>row.textContent.includes(${JSON.stringify(`${name} new result`)}))
        && !rows.some(row=>row.dataset.section==='answer' && row.textContent.includes(${JSON.stringify(name)}));
    `));
  } finally {
    await disposeAll([
      () => repo.cleanup(),
      async () => {
        server.closeAllConnections();
        await new Promise((resolve) => server.close(resolve));
      },
      () => evaluate(`document.querySelector('[aria-label="Close Inbox"]')?.click();`),
      async () => { if (session) assert.ok((await http("DELETE", `/sessions/${session}`)).status < 300); },
      () => http("DELETE", `/config/remote-connections/${connection.id}`),
    ]);
  }
});

// Catches stale all-read agent options without removing the current filter.
test("Inbox agent choices exclude all-read names and retain a selected name", { timeout: 60000 }, async () => {
  const repo = makeRepo("inbox-agent-choices");
  const names = [`Read agent ${randomUUID()}`, `Unread agent ${randomUUID()}`];
  const recovery = {
    id: randomUUID(), name: `To answer ${randomUUID()}`,
    transport: { type: "Direct", url: "http://127.0.0.1:9" },
    auth_username: "fixture", enabled: true,
  };
  const cleanups = [() => repo.cleanup()];
  try {
    for (const name of names) {
      const tuic = randomUUID();
      const session = await http("POST", "/sessions", { cwd: repo.path, tuic_session: tuic, shell: "/bin/sh" });
      assert.equal(session.status, 201, JSON.stringify(session));
      cleanups.push(async () => assert.ok((await http("DELETE", `/sessions/${session.body.session_id}`)).status < 300));
      const mcp = new Mcp();
      cleanups.push(() => mcp.close());
      await mcp.init();
      const registered = await mcp.tool("agent", { action: "register", tuic_session: tuic, name, path: repo.path });
      assert.equal(registered.ok, true, JSON.stringify(registered));
      const renamed = await mcp.tool("session", { action: "rename", session_id: session.body.session_id, name });
      assert.equal(renamed.error, undefined, JSON.stringify(renamed));
      const report = await mcp.tool("progress", { type: "done", text: `${name} result` });
      assert.ok(Number.isInteger(report.id), JSON.stringify(report));
    }
    cleanups.push(() => http("DELETE", `/config/remote-connections/${recovery.id}`));
    const saved = await http("PUT", "/config/remote-connections", { base: null, connection: recovery });
    assert.equal(saved.status, 200, JSON.stringify(saved));
    await evaluate(`if (!document.querySelector('#inbox-panel')) document.querySelector('[title="Open the Inbox"]').click();`);
    cleanups.push(() => evaluate(`document.querySelector('[aria-label="Close Inbox"]')?.click();`));
    const options = () => evaluate(`return [...document.querySelector('#inbox-panel select[aria-label="Filter by agent or bot"]').options].map(option=>option.value);`);
    await waitFor("named unread agents and pending answer choices", async () => {
      const values = await options();
      return [...names, recovery.name].every(name => values.includes(name));
    });
    await evaluate(`document.querySelector(${JSON.stringify(`[aria-label="Mark read: ${names[0]}"]`)}).click();`);
    await waitFor("all-read agent removed from choices", async () => !(await options()).includes(names[0]));
    const afterRead = await options();
    assert.equal(afterRead.includes(names[0]), false);
    assert.equal(afterRead.includes(names[1]), true);
    assert.equal(afterRead.includes(recovery.name), true);
    await evaluate(`
      const select=document.querySelector('#inbox-panel select[aria-label="Filter by agent or bot"]');
      select.value=${JSON.stringify(names[1])}; select.dispatchEvent(new Event('change',{bubbles:true}));
      document.querySelector(${JSON.stringify(`[aria-label="Mark read: ${names[1]}"]`)}).click();
    `);
    await waitFor("selected agent's result marked read", () => evaluate(`return !!document.querySelector(${JSON.stringify(`[aria-label="Mark unread: ${names[1]}"]`)});`));
    const selected = await evaluate(`
      const select=document.querySelector('#inbox-panel select[aria-label="Filter by agent or bot"]');
      return {value:select.value,options:[...select.options].map(option=>option.value)};
    `);
    assert.equal(selected.value, names[1]);
    assert.equal(selected.options.includes(names[1]), true);
    assert.equal(selected.options.includes(names[0]), false);
    await evaluate(`
      const select=document.querySelector('#inbox-panel select[aria-label="Filter by agent or bot"]');
      select.value=''; select.dispatchEvent(new Event('change',{bubbles:true}));
    `);
    const cleared = await options();
    assert.equal(cleared.includes(names[0]), false);
    assert.equal(cleared.includes(names[1]), false);
    assert.equal(cleared.includes(recovery.name), true);
    if (process.env.INBOX_FILTER_E2E_EVIDENCE) writeFileSync(process.env.INBOX_FILTER_E2E_EVIDENCE, JSON.stringify({ names, recovery: recovery.name, afterRead, selected, cleared }, null, 2));
  } finally {
    await disposeAll(cleanups);
  }
});
