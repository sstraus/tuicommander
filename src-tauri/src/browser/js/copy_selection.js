(() => {
  let win = window;
  let doc = document;
  let el = doc.activeElement;
  // Same-origin frames only. DEFERRED (2026-11-29): a cross-origin focused frame
  // needs Runtime.evaluate in that frame's execution context.
  while (el && el.tagName === 'IFRAME') {
    try {
      win = el.contentWindow;
      doc = el.contentDocument;
      el = doc.activeElement;
    } catch (_) {
      break;
    }
  }
  if (el && (el.tagName === 'TEXTAREA' || (el.tagName === 'INPUT' && typeof el.selectionStart === 'number'))) {
    return el.value.substring(el.selectionStart, el.selectionEnd);
  }
  return String(win.getSelection());
})()
