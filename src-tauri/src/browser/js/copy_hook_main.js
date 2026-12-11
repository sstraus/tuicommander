(() => {
  const bridge = window.__tuicCopy;
  if (typeof bridge !== 'function') return;
  const active = () => !navigator.userActivation || navigator.userActivation.isActive;
  const clipboard = navigator.clipboard;
  if (clipboard && clipboard.writeText) {
    const original = clipboard.writeText.bind(clipboard);
    clipboard.writeText = (text) => {
      if (active()) bridge(String(text));
      return original(text);
    };
  }
  // execCommand('copy') also fires a copy event: the isolated hook forwards it.
})()
