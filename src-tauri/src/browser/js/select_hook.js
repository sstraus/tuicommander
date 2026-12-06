(() => {
  if (window.__tuicSelectHook) return;
  window.__tuicSelectHook = true;
  let seq = 0;
  let open = null;
  const send = (message) => {
    try {
      window.__tuicSelect(JSON.stringify(message));
    } catch (_) {}
  };
  const closeOpen = () => {
    if (open) send({ kind: 'close', id: open });
    open = null;
  };
  document.addEventListener('mousedown', (event) => {
    const select = event.target instanceof Element ? event.target.closest('select') : null;
    if (!select) return closeOpen();
    // DEFERRED (2026-11-29) - multi-select and <datalist> keep the native behaviour:
    // listboxes draw in the page, and a datalist popup is not in the screencast yet.
    // Multi-selects, listboxes and disabled selects have no popup to replace.
    if (event.button !== 0 || select.multiple || select.size > 1 || select.disabled) return;
    event.preventDefault();
    select.focus();
    closeOpen();
    open = 's' + (++seq);
    select.setAttribute('data-tuic-select', open);
    const rect = select.getBoundingClientRect();
    send({
      kind: 'open', id: open, x: rect.left, y: rect.bottom, width: rect.width,
      options: Array.from(select.options, (o) => ({
        value: o.value, label: o.label || o.text, selected: o.selected, disabled: o.disabled,
      })),
    });
  }, true);
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') closeOpen();
  }, true);
})();
