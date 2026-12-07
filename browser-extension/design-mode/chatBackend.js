import {encodeCaptureWithin} from './captureEncoding.js';
import {captureVisibleTab} from './browserCommands.js';
// chat_wait holds for 25 s on the host; the native request must outlast it.
const WAIT_TIMEOUT_MS = 35000;
// TUIC accepts at most 128 KiB of screenshot and 8 KiB of selection.
const MAX_SHOT_BYTES = 96 * 1024;
const MAX_SELECTION_CHARS = 2000;

// The reviewed page the user attaches: the active tab, never a URL the panel supplies.
async function pageContext(chrome, activeTab, withShot) {
  const tab = await activeTab();
  const url = new URL(tab.url);
  if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password) throw new Error('Select an HTTP(S) page to attach.');
  let selection = '';
  try {
    const [reply] = await chrome.scripting.executeScript({target:{tabId:tab.id},func:() => String(getSelection() ?? '')});
    selection = String(reply?.result ?? '').slice(0, MAX_SELECTION_CHARS);
  } catch { /* No host access for this page: the URL alone is still attached. */ }
  const page = {url:tab.url, selection};
  if (!withShot) return {page};
  if (!tab.active) throw new Error('tab_not_visible: The page must be visible to attach a screenshot.');
  const data = await captureVisibleTab(chrome, tab.windowId);
  const capture = await encodeCaptureWithin(await createImageBitmap(await (await fetch(data)).blob()), {format:'webp'}, MAX_SHOT_BYTES);
  return {page, screenshot:capture.image};
}

export async function chatRequest(message, {request, chrome, activeTab}) {
  const {sessionId} = message;
  if (typeof sessionId !== 'string' || !sessionId) throw new Error('Select an agent first.');
  if (message.kind === 'chat_read' || message.kind === 'chat_wait' || message.kind === 'chat_cancel') {
    const fields = {sessionId, pollOwner:message.pollOwner, pollGeneration:message.pollGeneration, since:Number.isSafeInteger(message.since) ? message.since : 0, ...(Number.isSafeInteger(message.epoch) ? {epoch:message.epoch} : {})};
    return request(message.kind, fields, message.kind === 'chat_wait' ? WAIT_TIMEOUT_MS : undefined);
  }
  if (message.kind === 'chat_send') {
    if (typeof message.text !== 'string' || typeof message.idempotencyKey !== 'string') throw new Error('Message and idempotency key are required.');
    const attach = message.attach;
    if (attach !== undefined && attach !== 'page' && attach !== 'screenshot') throw new Error('attach must be page or screenshot.');
    const context = attach ? await pageContext(chrome, activeTab, attach === 'screenshot') : {};
    return request('chat_send', {sessionId, text:message.text, idempotencyKey:message.idempotencyKey, ...(attach ? {attach} : {}), ...context});
  }
  throw new Error('unknown_chat_command');
}
