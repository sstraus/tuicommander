const $ = (id) => document.getElementById(id);
let current;
const cards = new Map();
const status = (text, error = false, tone = '') => { $('status-text').textContent = text; $('status').dataset.error = String(error); $('status').dataset.tone = error ? '' : tone; };
const fail = (error) => status(error.message, true);
async function call(message) {
  const response = await chrome.runtime.sendMessage(message);
  if (!response?.ok) throw new Error(response?.error ?? 'Extension worker unavailable.');
  return response.result;
}
const node = (tag, text, className) => {
  const element = document.createElement(tag); if (text) element.textContent = text; if (className) element.className = className; return element;
};
const SVG = 'http://www.w3.org/2000/svg';
const icon = (name) => { const svg = document.createElementNS(SVG, 'svg'); const use = document.createElementNS(SVG, 'use'); use.setAttribute('href', `#${name}`); svg.append(use); return svg; };
const button = (text, className = 'btn', iconName) => { const element = node('button', undefined, className); element.type = 'button'; if (iconName) element.append(icon(iconName)); element.append(text); return element; };
// Display only: Rust resolves the source and writes it as one `source:` line of the evidence block.
function sourceOf(pick) {
  const line = typeof pick.evidence === 'string' ? /^source: (.+)$/m.exec(pick.evidence)?.[1] : undefined;
  if (!line) return undefined;
  const full = line.replace(/:(\d+):\d+$/, ':$1');
  return {full, short: full.split(/[\\/]/).pop()};
}
function renderErrors(draft, errors, selection) {
  $('errors').replaceChildren();
  if (!errors.length) return;
  const section = node('article', undefined, 'card errors-card');
  const badge = node('span', String(errors.length), 'badge'); badge.setAttribute('aria-label', `${errors.length} page errors`);
  const head = node('div', undefined, 'card-h'); head.append(icon('i-warn'), node('span', 'Page errors', 'card-t ui'), badge);
  const attach = document.createElement('input'); attach.type = 'checkbox'; attach.checked = draft.attachErrors === true;
  attach.onchange = () => call({kind:'attach_errors',tabId:draft.tabId,attach:attach.checked}).then(render).catch(fail);
  const label = node('label', 'Attach to feedback', 'check'); label.prepend(attach);
  const list = node('pre', errors.map((error) => `[${error.kind}] ${error.message}${error.source ? `\n  at ${error.source}${error.line === undefined ? '' : `:${error.line}${error.column === undefined ? '' : `:${error.column}`}`}` : ''}`).join('\n'));
  const only = button('Send errors only', 'btn primary', 'i-send'); only.disabled = !selection;
  only.onclick = async () => {
    only.disabled = true;
    try { const result = await call({kind:'send',tabId:draft.tabId,errorsOnly:true}); render(result.draft); status(result.outcome.typed ? 'Errors delivered now.' : 'Errors queued for the next idle window.', false, 'ok'); }
    catch (error) { fail(error); await refresh(); }
  };
  const clear = button('Clear errors', 'btn ghost', 'i-trash'); clear.onclick = () => call({kind:'clear_errors',tabId:draft.tabId}).then(render).catch(fail);
  const actions = node('div', undefined, 'actions'); actions.append(only, clear);
  const body = node('div', undefined, 'card-b'); body.append(list, label, actions);
  section.append(head, body);
  $('errors').append(section);
}
function renderHeader(draft) {
  const connected = draft.connection?.startsWith('Connected');
  const dot = $('connection-dot');
  dot.dataset.state = connected ? 'ok' : draft.connection?.startsWith('Connecting') ? 'pending' : 'error';
  dot.setAttribute('aria-label', draft.connection ?? 'Unknown connection'); dot.title = draft.connection ?? '';
  $('repo').textContent = draft.repoPath ? draft.repoPath.split(/[\\/]/).filter(Boolean).pop() : 'Open Design Mode from TUICommander to select a repository.';
  $('repo').title = draft.repoPath ?? '';
  $('branch').textContent = draft.branch ?? ''; $('branch').hidden = !draft.branch;
  $('connection').textContent = draft.connection; $('connection').hidden = connected || !draft.connection;
}
function renderServers(draft) {
  $('servers-label').textContent = `Dev servers (${draft.servers?.servers?.length ?? 0})`;
  $('server-list').replaceChildren();
  for (const server of draft.servers?.servers ?? []) {
    const open = node('button', undefined, 'server'); open.type = 'button'; open.title = `Open ${server.url}`;
    const dot = node('span', undefined, 'dot'); dot.dataset.state = 'ok';
    open.append(dot, node('code', server.url), node('span', undefined, 'spacer'), node('span', `${server.source}${server.pid ? ' · pid ' + server.pid : ''}`, 'meta'));
    open.onclick = () => call({kind:'open_server',url:server.url}).catch(fail); $('server-list').append(open);
  }
  if (draft.servers?.scanNotice) $('server-list').append(node('p', draft.servers.scanNotice, 'muted'));
  if (!draft.servers?.servers?.length) $('server-list').append(node('p', 'No running dev server found. Use the address bar or start your configured Run Script.', 'muted'));
  const actions = node('div', undefined, 'actions');
  const refreshServers = button('Refresh servers and agents', 'btn ghost', 'i-refresh'); refreshServers.onclick = () => call({kind:'refresh'}).then(render).catch(fail); actions.append(refreshServers);
  if (draft.servers?.canStart) { const start = button('Start dev server', 'btn', 'i-play'); start.onclick = () => call({kind:'start_server'}).then(render).catch(fail); actions.append(start); }
  $('server-list').append(actions);
}
function renderAgents(draft, selection) {
  if (draft.agentNotice) status(draft.agentNotice, true);
  $('agent').replaceChildren();
  const others = node('optgroup'); others.label = 'Other agents';
  for (const agent of draft.agents ?? []) {
    const starter = agent.sessionId === draft.armedSessionId;
    const option = node('option', `${agent.label.slice(0,120)}${starter ? ' · started Design Mode' : ''}`); option.value = agent.sessionId; option.title = agent.label;
    if (starter) $('agent').prepend(option); else others.append(option);
  }
  if (others.children.length) $('agent').append(others);
  if (!draft.agents?.length) { const reason = draft.connection.startsWith('Connected') ? 'No live agents in this repository' : 'Connection unavailable — see reason above'; const option = node('option', reason); option.value = ''; $('agent').append(option); }
  if (!selection && draft.agents?.length) { const option = node('option', 'Choose another agent'); option.value = ''; $('agent').prepend(option); }
  $('agent').value = selection;
}
function renderCard(draft, pick) {
  const card = node('article', undefined, 'card');
  const head = node('div', undefined, 'card-h');
  const title = node('code', pick.raw.selector, 'card-t'); title.title = `${pick.raw.tagName} · ${(pick.raw.textContent ?? '').slice(0,80)}`;
  const remove = button('', 'iconbtn', 'i-trash'); remove.title = 'Delete pick'; remove.setAttribute('aria-label', 'Delete pick');
  remove.onclick = () => call({kind:'delete',tabId:draft.tabId,id:pick.id}).then(render).catch(fail);
  head.append(node('span', undefined, 'n'), title, remove);
  const body = node('div', undefined, 'card-b');
  const source = sourceOf(pick);
  if (source || pick.raw.elementPath) {
    const loc = node('div', undefined, 'loc');
    if (source) { const file = node('b', source.short); file.title = source.full; loc.append(file); }
    if (pick.raw.elementPath) { const path = node('span', pick.raw.elementPath.replace(/ > /g, ' › ')); path.title = pick.raw.fullPath ?? pick.raw.elementPath; loc.append(path); }
    body.append(loc);
  }
  if (pick.image) { const image = node('img', undefined, 'thumb'); image.src = pick.image; image.alt = 'Selected element'; body.append(image); }
  if (pick.captureError) body.append(node('p', pick.captureError, 'muted'));
  const box = node('div', undefined, 'comment');
  const comment = node('textarea'); comment.rows = 2; comment.placeholder = 'What should change?'; comment.setAttribute('aria-label', `Comment on ${pick.raw.selector}`); comment.value = pick.comment;
  comment.addEventListener('input', () => { call({kind:'edit',tabId:draft.tabId,id:pick.id,comment:comment.value}).catch(fail); });
  box.append(comment);
  const details = node('details'); const summary = node('summary'); summary.append(icon('i-chev'), 'Raw data · styles · tokens');
  details.append(summary, node('pre', typeof pick.evidence === 'string' ? pick.evidence : JSON.stringify(pick.raw, null, 2)));
  body.append(box, details);
  card.append(head, body);
  return card;
}
function render(draft) {
  if (!draft) return;
  current = draft;
  const history = draft.actionHistory ?? [];
  $('actions-label').textContent = `Agent actions (${history.length})`;
  $('action-history').replaceChildren(...history.map((entry) => { const row = node('p', `${new Date(entry.when).toLocaleTimeString()} · ${entry.who} · ${entry.action} · ${entry.ok ? 'done' : 'failed'}`); row.dataset.ok = String(entry.ok); return row; }));
  renderHeader(draft);
  renderServers(draft);
  const selection = draft.selectedSessionId ?? '';
  renderAgents(draft, selection);
  const errors = draft.errors ?? [];
  const commented = draft.picks.filter((pick) => pick.comment.trim()).length;
  $('send').disabled = !selection || !(commented || (draft.attachErrors && errors.length));
  $('send-label').textContent = commented ? `Send ${commented}` : 'Send';
  $('picks-count').textContent = String(draft.picks.length);
  renderErrors(draft, errors, selection);
  globalThis.TuicChat?.update(draft);
  // Cards are keyed by pick id and never rebuilt or moved, so a comment being typed keeps its focus/caret
  // while later picks are appended. Picks only append or disappear, so the order is preserved.
  const ids = new Set(draft.picks.map((pick) => pick.id));
  for (const [id, card] of cards) if (!ids.has(id)) { card.remove(); cards.delete(id); }
  $('empty').hidden = draft.picks.length > 0;
  for (const pick of draft.picks) {
    if (cards.has(pick.id)) continue;
    const card = renderCard(draft, pick);
    cards.set(pick.id, card); $('cards').append(card);
  }
  draft.picks.forEach((pick, index) => { cards.get(pick.id).querySelector('.n').textContent = String(index + 1); });
}
async function refresh() { try { render(await call({kind:'snapshot'})); } catch(error) { fail(error); } }
$('agent').onchange = () => { if (current) call({kind:'select',tabId:current.tabId,sessionId:$('agent').value}).then(render).catch(fail); };
$('send').onclick = async () => {
  if (!current) return;
  $('send').disabled = true;
  try { const result = await call({kind:'send',tabId:current.tabId}); render(result.draft); status(result.outcome.typed ? 'Delivered now.' : 'Queued for the next idle window.', false, 'ok'); }
  catch (error) { fail(error); await refresh(); }
};
$('pick').onclick = () => call({kind:'arm'}).then(() => status('Click one element. Escape cancels.')).catch(fail);
$('multi').onclick = () => call({kind:'arm',multi:true}).then(() => status('Pick elements. Stop or Escape ends picking.')).catch(fail);
$('stop').onclick = () => call({kind:'stop'}).then(() => status('Picking stopped.')).catch(fail);
// Picks | Chat. The Chat view mounts into #chat-view; this only switches visibility.
for (const tab of [$('tab-picks'), $('tab-chat')]) tab.onclick = () => {
  for (const other of [$('tab-picks'), $('tab-chat')]) {
    const selected = other === tab;
    other.setAttribute('aria-selected', String(selected));
    $(other.getAttribute('aria-controls')).hidden = !selected;
  }
};
$('settings-toggle').onclick = () => {
  const open = $('settings').hidden;
  $('settings').hidden = !open; $('settings-toggle').setAttribute('aria-expanded', String(open));
};
chrome.runtime.onMessage.addListener((message) => { if (message.kind === 'changed') refresh(); });
refresh();
setInterval(refresh, 5000);

// One owner click: Chrome's all-sites grant (required for capture without a toolbar gesture, and for
// remote scripting) plus TUIC's consent for the armed session on this host.
$('grant-host').onclick = async () => {
  try {
    const [tab] = await chrome.tabs.query({active:true,lastFocusedWindow:true});
    const url = new URL(tab.url);
    if (!['http:','https:'].includes(url.protocol)) throw new Error('Select an HTTP(S) page first.');
    // Localhost eval needs no all-sites grant: declining Chrome's prompt must not block its consent.
    const local = ['localhost','127.0.0.1','[::1]'].includes(url.hostname);
    if (!(await chrome.permissions.request({origins:['<all_urls>']})) && !local) throw new Error('Chrome permission declined. Agents stay blocked on this host; invoke the Design Mode browser action for temporary capture access.');
    await call({kind:'consent_host'});
    $('grants').textContent = `Agents in this Design Mode session may capture, inspect and run JavaScript on ${url.hostname}.`;
  } catch (error) { $('grants').textContent = error.message; }
};
