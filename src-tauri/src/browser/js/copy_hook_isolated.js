(() => {
  const send = (text) => {
    if (text && typeof window.__tuicCopy === 'function') window.__tuicCopy(text);
  };
  const forward = (event) => {
    const set = event.clipboardData && event.clipboardData.getData('text/plain');
    if (set) return send(set);
    const el = document.activeElement;
    if (el && typeof el.selectionStart === 'number' && el.selectionStart !== el.selectionEnd) {
      return send(el.value.substring(el.selectionStart, el.selectionEnd));
    }
    send(String(window.getSelection()));
  };
  // Bubble phase on window: runs after the page's own handlers set clipboardData.
  window.addEventListener('copy', forward, false);
  window.addEventListener('cut', forward, false);
})()
