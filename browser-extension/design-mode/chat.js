// Chat view of the side panel: a transcript of the selected same-repository agent plus a composer, over the
// worker's chat_read / chat_wait / chat_send. Classic script (no imports); needs markdown.js and chatLog.js first.
// All agent and page text reaches the DOM through textContent or TuicMarkdown, never innerHTML.
(function () {
  const Log = globalThis.TuicChatLog;
  const Markdown = globalThis.TuicMarkdown;
  const CONTEXT_MARK = '\n\nBrowser context attached by the user';
  const $ = (id) => document.getElementById(id);
  const el = (tag, className, text) => { const node = document.createElement(tag); if (className) node.className = className; if (text !== undefined) node.textContent = text; return node; };
  const SVG = 'http://www.w3.org/2000/svg';
  const icon = (name) => { const svg = document.createElementNS(SVG, 'svg'); const use = document.createElementNS(SVG, 'use'); use.setAttribute('href', `#${name}`); svg.append(use); return svg; };
  const iconButton = (name, title) => { const b = el('button', 'iconbtn'); b.type = 'button'; b.title = title; b.setAttribute('aria-label', title); b.append(icon(name)); return b; };
  const copy = (text) => navigator.clipboard?.writeText(text).catch(() => {});
  const seconds = (entry) => Math.max(0, ((entry.endedAt ?? Date.now()) - entry.startedAt) / 1000);

  function start() {
    const view = $('chat-view');
    if (!view) return;
    const sessions = new Map();
    let agents = [];
    let selected = '';
    let loopToken = 0;
    const pollOwner = crypto.randomUUID();
    let pollSession = '';
    let notice = '';
    const call = async (message) => {
      const response = await chrome.runtime.sendMessage(message);
      if (!response?.ok) throw new Error(response?.error ?? 'Extension worker unavailable.');
      return response.result;
    };

    view.replaceChildren();
    const picker = el('select'); picker.id = 'chat-agent'; picker.setAttribute('aria-label', 'Agent');
    const selectBox = el('div', 'select'); selectBox.append(picker, icon('i-down'));
    const bar = el('div', 'bar'); bar.append(selectBox);
    const banner = el('p', 'banner'); banner.id = 'chat-banner'; banner.hidden = true; banner.setAttribute('role', 'status');
    banner.append(icon('i-q'), el('span', '', 'The agent is waiting for you'));
    const noticeLine = el('p', 'muted notice'); noticeLine.id = 'chat-notice'; noticeLine.hidden = true; noticeLine.setAttribute('role', 'status');
    const msgs = el('div', 'msgs'); msgs.id = 'chat-log';
    const scroller = el('div', 'body'); scroller.id = 'chat-scroll'; scroller.append(noticeLine, msgs);
    const field = el('textarea'); field.id = 'chat-input'; field.rows = 2; field.setAttribute('aria-label', 'Message');
    const pageToggle = el('button', 'btn ghost'); pageToggle.type = 'button'; pageToggle.title = 'Attach page URL and selection'; pageToggle.append(icon('i-page'), 'Page');
    const shotToggle = el('button', 'btn ghost'); shotToggle.type = 'button'; shotToggle.title = 'Attach screenshot'; shotToggle.append(icon('i-shot'), 'Screenshot');
    const sendButton = el('button', 'btn primary'); sendButton.type = 'button'; sendButton.id = 'chat-send'; sendButton.title = 'Send'; sendButton.setAttribute('aria-label', 'Send'); sendButton.append(icon('i-send'));
    const row = el('div', 'row'); row.append(pageToggle, shotToggle, el('span', 'spacer'), el('span', 'hint', '⏎ send · ⇧⏎ new line'), sendButton);
    const composer = el('div', 'composer'); composer.append(field, row);
    view.append(bar, banner, scroller, composer);

    const fresh = () => ({log: Log.create(), epoch: undefined, nextSeq: 0, state: undefined, unavailable: '', draft: '', attach: '', outbox: [], retry: undefined, stick: true, sending: false, nodes: new Map(), open: new Set()});
    const sessionOf = (id) => { if (!sessions.has(id)) sessions.set(id, fresh()); return sessions.get(id); };
    const live = () => (selected ? sessionOf(selected) : undefined);

    function projectUser(text) {
      const at = text.indexOf(CONTEXT_MARK);
      return at < 0 ? {text, context: false} : {text: text.slice(0, at), context: true};
    }
    function userNode(text, context) {
      const bubble = el('div', 'user'); bubble.append(el('span', 'utext', text));
      if (context) { const chips = el('div', 'ctx'); const chip = el('span', 'chip'); chip.append(icon('i-page'), 'Page context'); chips.append(chip); bubble.append(chips); }
      const cp = iconButton('i-copy', 'Copy message'); cp.classList.add('msg-cp'); cp.onclick = () => copy(text); bubble.append(cp);
      return bubble;
    }
    function agentNode(entry, s) {
      const wrap = el('div', 'agent'); wrap.append(Markdown.render(entry.text, copy));
      const cp = iconButton('i-copy', 'Copy message'); cp.classList.add('msg-cp'); cp.onclick = () => copy(entry.text); wrap.append(cp);
      return wrap;
    }
    function thoughtNode(entry, s) {
      const d = el('details', 'reason'); d.dataset.entry = entry.id; d.open = s.open.has(entry.id);
      d.ontoggle = () => { if (d.open) s.open.add(entry.id); else s.open.delete(entry.id); };
      const secs = Math.round(seconds(entry));
      const sum = el('summary'); sum.append(icon('i-think'), secs >= 1 ? `Thought for ${secs}s` : 'Thought');
      d.append(sum, el('div', 'reason-b', entry.text));
      return d;
    }
    function toolNode(entry, s) {
      const call = entry.call;
      const d = el('details', 'tool'); d.dataset.entry = entry.id; d.open = s.open.has(entry.id);
      d.ontoggle = () => { if (d.open) s.open.add(entry.id); else s.open.delete(entry.id); };
      const dot = el('span', 'sd'); dot.dataset.status = Log.running(call) ? 'run' : call.status ?? 'completed';
      const detail = Log.toolDetail(call);
      const head = el('summary', 'tool-h');
      head.append(dot, el('span', 'nm', call.title), el('span', 'path', detail.split('\n')[0]));
      if (entry.endedAt && seconds(entry) >= 0.1) head.append(el('span', 'dur', `${seconds(entry).toFixed(1)}s`));
      d.append(head);
      if (detail) d.append(el('pre', 'tool-b', detail.slice(0, 4000)));
      return d;
    }
    const builders = {user: (e) => { const p = projectUser(e.text); return userNode(p.text, p.context); }, agent: agentNode, thought: thoughtNode, tool: toolNode};

    function questionNode(s) {
      const state = s.state;
      if (!state?.awaitingInput && state?.agentState !== 'awaiting_input') return undefined;
      const prompt = state.choicePrompt;
      const card = state.questionCard;
      const first = card?.questions?.[0];
      const title = prompt?.title || first?.question || state.questionText || '';
      // Options carry the text typed back: the dialog's own key for a live choice dialog, else the 1-based number.
      const options = prompt?.options?.length
        ? prompt.options.map((option) => ({key: String(option.key), label: option.label}))
        : (first?.options ?? []).map((option, index) => ({key: String(index + 1), label: option.label}));
      if (!title && !options.length) return undefined;
      const box = el('div', 'question'); box.id = 'chat-question';
      const q = el('div', 'q'); q.append(icon('i-q'), el('span', '', title)); box.append(q);
      if (options.length) {
        const list = el('div', 'opts');
        for (const option of options) {
          const b = el('button', 'btn opt'); b.type = 'button'; b.dataset.key = option.key;
          b.append(el('kbd', '', option.key), option.label);
          b.onclick = () => submit(option.key, option.label);
          list.append(b);
        }
        box.append(list);
      }
      return box;
    }

    function render() {
      const s = live();
      const awaiting = Boolean(s?.state?.awaitingInput || s?.state?.agentState === 'awaiting_input');
      const count = $('chat-count');
      if (count) { count.hidden = !awaiting; count.textContent = awaiting ? '1' : ''; count.classList.toggle('attn', awaiting); }
      banner.hidden = !awaiting;
      picker.replaceChildren();
      for (const agent of agents) { const option = el('option', '', agent.label.slice(0, 120)); option.value = agent.sessionId; option.title = agent.label; picker.append(option); }
      if (!agents.length) { const option = el('option', '', 'No agents connected'); option.value = ''; picker.append(option); }
      picker.value = selected;
      field.disabled = !s;
      field.placeholder = !s ? 'Select an agent to chat' : awaiting ? 'Answer or type a message…' : 'Message the agent…';
      pageToggle.setAttribute('aria-pressed', String(s?.attach === 'page')); pageToggle.disabled = !s;
      shotToggle.setAttribute('aria-pressed', String(s?.attach === 'screenshot')); shotToggle.disabled = !s;
      sendButton.disabled = !s || s.sending || !field.value.trim();
      const message = !s ? '' : s.unavailable ? `Transcript not available${s.unavailable.trim() ? `: ${s.unavailable.trim()}` : ''}` : notice;
      noticeLine.hidden = !message; noticeLine.textContent = message;
      if (!s) { msgs.replaceChildren(); return; }
      const wanted = [];
      for (const entry of s.log.entries) {
        const cached = s.nodes.get(entry.id);
        if (cached?.rev === entry.rev) { wanted.push(cached.node); continue; }
        const node = builders[entry.kind](entry, s);
        s.nodes.set(entry.id, {rev: entry.rev, node}); wanted.push(node);
      }
      for (const item of s.outbox) {
        wanted.push(userNode(item.text, item.attach !== ''));
        wanted.push(el('div', 'queued', item.typed ? 'Delivered now' : 'Queued for the next idle window'));
      }
      const working = s.state?.agentState === 'working' && !s.unavailable;
      if (working) { const w = el('div', 'working'); w.id = 'chat-working'; const dot = el('span', 'dot'); dot.dataset.state = 'pending'; w.append(dot, 'Working…'); wanted.push(w); }
      const question = questionNode(s); if (question) wanted.push(question);
      // Move only what is out of place so a text selection inside a settled message survives a refresh.
      wanted.forEach((node, index) => { if (msgs.children[index] !== node) msgs.insertBefore(node, msgs.children[index] ?? null); });
      while (msgs.children.length > wanted.length) msgs.lastElementChild.remove();
      if (s.stick) scroller.scrollTop = scroller.scrollHeight;
    }

    // An echoed user turn settles the outbox entry that sent it.
    function settleOutbox(s) {
      const echoed = s.log.entries.filter((entry) => entry.kind === 'user').map((entry) => projectUser(entry.text).text.trim());
      s.outbox = s.outbox.filter((item) => !echoed.slice(item.after).includes(item.sent.trim()));
    }
    function apply(id, result, request) {
      const s = sessionOf(id);
      if (result?.state !== undefined) s.state = result.state ?? undefined;
      if (!Array.isArray(result?.updates)) return;
      const stale = !result.reset && (request.since !== s.nextSeq || request.epoch !== s.epoch);
      if (stale) return;
      if (result.reset) { s.log = Log.create(); s.nodes.clear(); for (const item of s.outbox) item.after = 0; }
      for (const update of result.updates) Log.fold(s.log, update);
      if (Number.isSafeInteger(result.epoch)) s.epoch = result.epoch;
      if (Number.isSafeInteger(result.nextSeq)) s.nextSeq = result.nextSeq;
      s.unavailable = '';
      settleOutbox(s);
    }
    const isVisible = () => !view.hidden;
    async function pull(kind, id, token) {
      const s = sessionOf(id);
      const request = {kind, sessionId: id, pollOwner, pollGeneration:token, since: s.nextSeq, ...(s.epoch === undefined ? {} : {epoch: s.epoch})};
      try {
        const result = await call(request);
        if (token !== loopToken) return false;
        notice = '';
        apply(id, result, request);
        return true;
      } catch (error) {
        if (token !== loopToken || error.message === 'poll_superseded') return false;
        const match = /^transcript_unavailable:?\s*(.*)$/s.exec(error.message);
        if (match) { s.unavailable = match[1] || 'This agent keeps no readable transcript.'; s.state = undefined; return false; }
        notice = error.message;
        return false;
      } finally { if (id === selected) render(); }
    }
    // Each panel generation supersedes its predecessor on the host. A new
    // loop never queues behind a previous agent's native request or timeout.
    function startLoop() {
      const token = (loopToken += 1);
      const id = selected;
      if (!id || !isVisible()) {
        if (pollSession) void call({kind:'chat_cancel', sessionId:pollSession, pollOwner, pollGeneration:token}).catch(() => {});
        return;
      }
      pollSession = id;
      void Promise.resolve().then(async () => {
        if (token !== loopToken) return;
        await pull('chat_read', id, token);
        if (token !== loopToken || sessionOf(id).unavailable) return;
        while (token === loopToken && isVisible() && selected === id) {
          const ok = await pull('chat_wait', id, token);
          if (sessionOf(id).unavailable) return;
          if (!ok && token === loopToken && isVisible()) await new Promise((resolve) => setTimeout(resolve, 3000));
        }
      });
    }

    async function submit(text, shown) {
      const s = live();
      if (!s || s.sending || !text.trim()) return;
      const id = selected;
      s.sending = true; render();
      const attach = shown === undefined ? s.attach : '';
      // The same text retried after a failure reuses its key, so a lost reply never duplicates the message.
      const key = s.retry && s.retry.text === text && s.retry.attach === attach ? s.retry.key : crypto.randomUUID();
      s.retry = {text, attach, key};
      try {
        const outcome = await call({kind: 'chat_send', sessionId: id, text, idempotencyKey: key, ...(attach ? {attach} : {})});
        s.retry = undefined; notice = '';
        s.outbox.push({text: shown ?? text, sent: text, typed: outcome?.typed === true, attach, after: s.log.entries.filter((entry) => entry.kind === 'user').length});
        if (shown === undefined) { s.draft = ''; s.attach = ''; field.value = ''; }
        s.stick = true;
      } catch (error) { notice = error.message; }
      finally { s.sending = false; render(); }
    }

    field.addEventListener('input', () => { const s = live(); if (s) s.draft = field.value; render(); });
    field.addEventListener('keydown', (event) => {
      if (event.key !== 'Enter' || event.shiftKey || event.isComposing) return;
      event.preventDefault(); submit(field.value);
    });
    sendButton.onclick = () => submit(field.value);
    const toggle = (kind) => () => { const s = live(); if (!s) return; s.attach = s.attach === kind ? '' : kind; render(); };
    pageToggle.onclick = toggle('page'); shotToggle.onclick = toggle('screenshot');
    scroller.addEventListener('scroll', () => { const s = live(); if (s) s.stick = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 24; });
    picker.onchange = () => select(picker.value);

    function select(id) {
      selected = id;
      loopToken += 1;
      const s = live();
      field.value = s?.draft ?? '';
      notice = '';
      render();
      if (!s) { startLoop(); return; }
      s.stick = true;
      // Hidden: no long poll, but one read keeps the tab badge current.
      if (isVisible()) startLoop(); else { pollSession = selected; void pull('chat_read', selected, loopToken); }
    }
    new MutationObserver(() => {
      startLoop();
    }).observe(view, {attributes: true, attributeFilter: ['hidden']});

    // The panel pushes the live same-repository agents on every snapshot.
    globalThis.TuicChat = {
      update(draft) {
        agents = Array.isArray(draft?.agents) ? draft.agents : [];
        const ids = new Set(agents.map((agent) => agent.sessionId));
        const before = selected;
        if (!ids.has(selected)) selected = ids.has(draft?.armedSessionId) ? draft.armedSessionId : ids.has(draft?.selectedSessionId) ? draft.selectedSessionId : agents[0]?.sessionId ?? '';
        if (selected !== before) { select(selected); return; }
        // Hidden: no long poll, but one read keeps the tab badge current.
        if (selected && !isVisible()) void pull('chat_read', selected, loopToken);
        else render();
      },
    };
    render();
  }
  start();
})();
