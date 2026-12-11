(text) => {
  let doc = document;
  let el = doc.activeElement;
  while (el && el.tagName === 'IFRAME') {
    try {
      doc = el.contentDocument;
      el = doc.activeElement;
    } catch (_) {
      break;
    }
  }
  const target = el || doc.body;
  const data = new DataTransfer();
  data.setData('text/plain', text);
  const event = new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true, composed: true });
  const notPrevented = target.dispatchEvent(event);
  const editable = !!el && (el.isContentEditable
    || el.tagName === 'TEXTAREA' && !el.readOnly && !el.disabled
    || el.tagName === 'INPUT' && !el.readOnly && !el.disabled && typeof el.selectionStart === 'number');
  // An untrusted paste event has no default action: the caller inserts the text.
  return notPrevented && editable;
}
