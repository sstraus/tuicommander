(() => {
  let last = '';
  window.addEventListener('mouseover', (event) => {
    const target = event.target instanceof Element ? event.target : null;
    if (!target || typeof window.__tuicCursor !== 'function') return;
    const cursor = getComputedStyle(target).cursor || 'auto';
    if (cursor === last) return;
    last = cursor;
    window.__tuicCursor(cursor);
  }, true);
})()
