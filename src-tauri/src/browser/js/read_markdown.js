(() => {
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'SVG', 'IFRAME', 'HEAD']);
  const hidden = (el) => {
    const s = getComputedStyle(el);
    return s.display === 'none' || s.visibility === 'hidden';
  };
  const clean = (t) => t.replace(/\s+/g, ' ');
  const inline = (node) => {
    if (node.nodeType === 3) return clean(node.textContent);
    if (node.nodeType !== 1 || SKIP.has(node.tagName.toUpperCase()) || hidden(node)) return '';
    const inner = Array.from(node.childNodes, inline).join('');
    switch (node.tagName) {
      case 'A': {
        const href = node.getAttribute('href');
        return href && inner.trim() ? `[${inner.trim()}](${href})` : inner;
      }
      case 'B': case 'STRONG': return inner.trim() ? `**${inner.trim()}**` : '';
      case 'I': case 'EM': return inner.trim() ? `*${inner.trim()}*` : '';
      case 'CODE': return inner ? '`' + inner.trim() + '`' : '';
      case 'IMG': return node.alt ? `![${node.alt}](${node.getAttribute('src') || ''})` : '';
      case 'BR': return '\n';
      default: return inner;
    }
  };
  const block = (node, depth) => {
    if (node.nodeType !== 1) return node.nodeType === 3 ? clean(node.textContent).trim() : '';
    const tag = node.tagName;
    if (SKIP.has(tag.toUpperCase()) || hidden(node)) return '';
    const kids = () => Array.from(node.childNodes, (n) => block(n, depth)).filter(Boolean).join('\n\n');
    if (/^H[1-6]$/.test(tag)) return `${'#'.repeat(+tag[1])} ${inline(node).trim()}`;
    switch (tag) {
      case 'P': return inline(node).trim();
      case 'PRE': return '```\n' + node.innerText.replace(/\n$/, '') + '\n```';
      case 'BLOCKQUOTE': return kids().split('\n').map((l) => '> ' + l).join('\n');
      case 'UL': case 'OL':
        return Array.from(node.children).filter((li) => li.tagName === 'LI').map((li, i) => {
          const marker = tag === 'OL' ? `${i + 1}.` : '-';
          const own = Array.from(li.childNodes).filter((n) => !(n.nodeType === 1 && /^(UL|OL)$/.test(n.tagName)));
          const nested = Array.from(li.children).filter((n) => /^(UL|OL)$/.test(n.tagName)).map((n) => block(n, depth + 1).split('\n').map((l) => '  ' + l).join('\n'));
          return [`${marker} ${own.map(inline).join('').trim()}`, ...nested].join('\n');
        }).join('\n');
      case 'TABLE': {
        const rows = Array.from(node.rows, (r) => Array.from(r.cells, (c) => inline(c).trim().replace(/\|/g, '\\|')));
        if (!rows.length) return '';
        const head = rows[0];
        return [`| ${head.join(' | ')} |`, `| ${head.map(() => '---').join(' | ')} |`, ...rows.slice(1).map((r) => `| ${r.join(' | ')} |`)].join('\n');
      }
      case 'HR': return '---';
      default: {
        const anyBlock = Array.from(node.children).some((c) => /^(DIV|P|UL|OL|H[1-6]|PRE|TABLE|BLOCKQUOTE|SECTION|ARTICLE|MAIN|HEADER|FOOTER|NAV|ASIDE|FORM|FIELDSET)$/.test(c.tagName));
        return anyBlock ? kids() : inline(node).trim();
      }
    }
  };
  return block(document.body || document.documentElement, 0).replace(/\n{3,}/g, '\n\n').trim();
})()
