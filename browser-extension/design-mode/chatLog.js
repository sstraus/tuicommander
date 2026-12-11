// The Chat view's transcript: folds ACP session updates (what chat_read returns) into display entries.
// Mirrors the AI Chat reducer for the kinds the extension shows: chunks join, a tool-call update merges
// into the card it opened. Classic script (no imports) exposing globalThis.TuicChatLog.
(function () {
  const textOf = (content) => (content && typeof content === 'object' && content.type === 'text' ? String(content.text ?? '') : '');
  const joined = (record) => (Array.isArray(record.content) ? record.content.map(textOf).join('') : textOf(record.content));
  const create = () => ({entries: [], nextId: 1});
  const push = (log, entry) => { log.entries.push({id: `e${log.nextId}`, rev: 1, ...entry}); log.nextId += 1; return log.entries.at(-1); };
  const touch = (entry) => { entry.rev += 1; };
  function append(log, kind, text, messageId, now) {
    if (!text) return;
    const last = log.entries.at(-1);
    if (last?.kind === kind && (!messageId || !last.messageId || last.messageId === messageId)) {
      last.text += text; last.endedAt = now; if (messageId) last.messageId = messageId; touch(last); return;
    }
    push(log, {kind, text, messageId, startedAt: now, endedAt: now});
  }
  // A whole message replaces what its chunks built; an unseen id is a new message.
  function upsert(log, kind, record, now) {
    const text = joined(record);
    const id = typeof record.messageId === 'string' ? record.messageId : undefined;
    const held = id && log.entries.find((entry) => entry.kind === kind && entry.messageId === id);
    if (held) { if (text) { held.text = text; touch(held); } return; }
    append(log, kind, text, id, now);
  }
  function tool(log, record, now) {
    const id = String(record.toolCallId ?? '');
    if (!id) return;
    const fields = {title: record.title, kind: record.kind, status: record.status, content: record.content, locations: record.locations, rawInput: record.rawInput};
    const held = log.entries.find((entry) => entry.kind === 'tool' && entry.call.toolCallId === id);
    if (held) {
      for (const [key, value] of Object.entries(fields)) if (value !== undefined) held.call[key] = value;
      if (!running(held.call)) held.endedAt ??= now;
      touch(held); return;
    }
    const call = {toolCallId: id, title: fields.title ?? id};
    for (const [key, value] of Object.entries(fields)) if (value !== undefined) call[key] = value;
    push(log, {kind: 'tool', call, startedAt: now, endedAt: running(call) ? undefined : now});
  }
  const running = (call) => !call.status || call.status === 'pending' || call.status === 'in_progress';
  function fold(log, update, now = Date.now()) {
    if (!update || typeof update !== 'object') return;
    switch (update.sessionUpdate) {
      case 'user_message_chunk': append(log, 'user', textOf(update.content), update.messageId, now); break;
      case 'user_message': upsert(log, 'user', update, now); break;
      case 'agent_message_chunk': append(log, 'agent', textOf(update.content), update.messageId, now); break;
      case 'agent_message': upsert(log, 'agent', update, now); break;
      case 'agent_thought_chunk': append(log, 'thought', textOf(update.content), update.messageId, now); break;
      case 'agent_thought': upsert(log, 'thought', update, now); break;
      case 'tool_call': case 'tool_call_update': tool(log, update, now); break;
      default: break; // plans, usage, notices and config updates are not drawn in the side panel
    }
  }
  // A tool card's one-line detail: what it touched, or what it said.
  function toolDetail(call) {
    const paths = (call.locations ?? []).map((location) => location?.path).filter(Boolean);
    if (paths.length) return paths.join(', ');
    return (call.content ?? []).map((item) => (item?.type === 'diff' ? item.path : textOf(item?.content))).filter(Boolean).join('\n');
  }
  globalThis.TuicChatLog = {create, fold, running, toolDetail};
})();
