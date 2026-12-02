// Zurfer reader mode: replaces the page with its article text only.
// Run again (button or F9) to restore the original page.
// Built with DOM calls and textContent only: works under strict page
// security policies (CSP, Trusted Types) and never parses page text as HTML.
(() => {
  if (window.__zurferReader) { location.reload(); return; }
  // Score elements by the paragraph text directly inside them.
  const scores = new Map();
  for (const p of document.querySelectorAll('p')) {
    const len = p.textContent.trim().length;
    if (len < 60) continue;
    const parent = p.parentElement, grand = parent && parent.parentElement;
    if (parent) scores.set(parent, (scores.get(parent) || 0) + len);
    if (grand) scores.set(grand, (scores.get(grand) || 0) + len / 2);
  }
  let best = null, top = 0;
  for (const [el, s] of scores) if (s > top) { top = s; best = el; }
  if (!best || top < 400) { alert('Reader mode: no article text found on this page.'); return; }
  const title = ((document.querySelector('h1') || {}).textContent || document.title).trim();
  const parts = [];
  for (const el of best.querySelectorAll('h2, h3, h4, p, li, blockquote, pre')) {
    if (el.parentElement.closest('p, li, blockquote, pre')) continue; // nested: parent covers it
    if (el.closest('nav, aside, footer, form, figure, table, [role=navigation]')) continue;
    const text = el.textContent.trim();
    if (text) parts.push([el.tagName.toLowerCase(), text]);
  }
  window.stop();
  const make = (tag, text, style) => {
    const e = document.createElement(tag);
    if (text) e.textContent = text;
    if (style) Object.assign(e.style, style);
    return e;
  };
  const sans = "'Segoe UI', sans-serif";
  const head = make('head'), body = make('body', null, {
    maxWidth: '40em', margin: '3em auto', padding: '0 1.2em',
    font: '1.15em/1.7 Georgia, serif',
  });
  const meta = make('meta');
  meta.name = 'color-scheme';
  meta.content = 'light dark';
  head.append(meta, make('title', title));
  body.append(make('h1', title, { fontFamily: sans, lineHeight: '1.2' }));
  for (const [tag, text] of parts) {
    const style = tag[0] === 'h' ? { fontFamily: sans }
      : tag === 'blockquote' ? { margin: '1em 0', paddingLeft: '1em', borderLeft: '3px solid #2dd4bf' }
      : tag === 'pre' ? { whiteSpace: 'pre-wrap' } : null;
    body.append(make(tag === 'li' ? 'p' : tag, (tag === 'li' ? '• ' : '') + text, style));
  }
  document.documentElement.replaceChildren(head, body);
  document.documentElement.style.colorScheme = 'light dark';
  window.scrollTo(0, 0);
  window.__zurferReader = true;
})();
