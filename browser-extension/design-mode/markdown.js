// Safe Markdown subset for agent text. Builds DOM nodes only: agent and page text never reaches innerHTML,
// so markup in a message stays literal text. Classic script (no imports) exposing globalThis.TuicMarkdown.
(function () {
  const SAFE_LINK = /^(https?:|mailto:)/i;
  const INLINE = /`([^`\n]+)`|\*\*([^*\n]+)\*\*|(?<!\w)__([^_\n]+)__(?!\w)|\*([^*\s][^*\n]*)\*|(?<!\w)_([^_\s][^_\n]*)_(?!\w)|\[([^\]\n]+)\]\(([^)\s]+)\)/;
  const el = (tag, className, text) => {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  };
  // Inline spans; nested emphasis inside emphasis is rendered recursively, never as markup.
  function inline(parent, text) {
    let rest = text;
    while (rest) {
      const match = INLINE.exec(rest);
      if (!match) { parent.append(rest); return; }
      if (match.index) parent.append(rest.slice(0, match.index));
      const [whole, code, strong, strongU, em, emU, label, href] = match;
      if (code !== undefined) parent.append(el('code', '', code));
      else if (strong !== undefined || strongU !== undefined) { const node = el('strong'); inline(node, strong ?? strongU); parent.append(node); }
      else if (em !== undefined || emU !== undefined) { const node = el('em'); inline(node, em ?? emU); parent.append(node); }
      else if (SAFE_LINK.test(href)) {
        const link = el('a'); link.href = href; link.rel = 'noopener noreferrer'; link.target = '_blank'; link.title = href;
        inline(link, label); parent.append(link);
      } else parent.append(whole);
      rest = rest.slice(match.index + whole.length);
    }
  }
  function codeBlock(text, copy) {
    const pre = el('pre', 'code');
    const button = el('button', 'iconbtn cp'); button.type = 'button'; button.title = 'Copy code'; button.setAttribute('aria-label', 'Copy code');
    const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg'); const use = document.createElementNS('http://www.w3.org/2000/svg', 'use');
    use.setAttribute('href', '#i-copy'); svg.append(use); button.append(svg);
    button.onclick = () => copy(text);
    pre.append(button, el('code', '', text));
    return pre;
  }
  function render(source, copy = () => {}) {
    const out = document.createDocumentFragment();
    const lines = String(source ?? '').replace(/\r\n?/g, '\n').split('\n');
    let paragraph = [];
    let list;
    const flush = () => { if (paragraph.length) { const p = el('p'); inline(p, paragraph.join(' ')); out.append(p); paragraph = []; } };
    for (let i = 0; i < lines.length; i += 1) {
      const line = lines[i];
      const fence = /^\s{0,3}(```|~~~)/.exec(line);
      if (fence) {
        flush(); list = undefined;
        const body = [];
        // An unclosed fence runs to the end: a streaming message must not flicker between layouts.
        for (i += 1; i < lines.length && !lines[i].trimStart().startsWith(fence[1]); i += 1) body.push(lines[i]);
        out.append(codeBlock(body.join('\n'), copy));
        continue;
      }
      const item = /^\s*(?:([-*+])|(\d+)[.)])\s+(.*)$/.exec(line);
      if (item) {
        flush();
        const ordered = item[2] !== undefined;
        if (!list || list.tagName !== (ordered ? 'OL' : 'UL')) { list = el(ordered ? 'ol' : 'ul'); out.append(list); }
        const li = el('li'); inline(li, item[3]); list.append(li);
        continue;
      }
      list = undefined;
      const heading = /^\s{0,3}#{1,6}\s+(.*)$/.exec(line);
      if (heading) { flush(); const h = el('p', 'md-h'); inline(h, heading[1]); out.append(h); continue; }
      if (!line.trim()) { flush(); continue; }
      paragraph.push(line.trim());
    }
    flush();
    return out;
  }
  globalThis.TuicMarkdown = {render, inline};
})();
