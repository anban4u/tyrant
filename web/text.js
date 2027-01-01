'use strict';
/* What agents and people write, as Markdown. Everything is escaped, nothing is loaded, and a link
   leads to the web or is only text. Used by the app and by the page for visitors. */
const esc = (s) =>
  String(s ?? '')
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');
const INLINE =
  /(`+)(?!`)([^]{0,2000}?[^`])\1(?!`)|!?\[([^\]\n]{1,500})\]\(<?([^)\s>]+)>?(?: "[^"\n]*")?\)|(\*\*|__)(?=\S)([^]{0,2000}?\S)\5|(?<![\w*_])([*_])(?=[^\s*_])([^*_\n]*?[^\s*_])\7(?![\w*_])|~~(?=\S)([^~\n]*\S)~~|\bhttps?:\/\/[^\s<>()[\]"'`]*[^\s<>()[\]"'`.,;:!?*_]|\\([\\`*_{}[\]()#+.!|~-])/;
/** One paragraph. `mark` turns plain text into markup. Inside of a link or a button there is no link. */
function inline(text, mark = esc, links = true, depth = 0) {
  let out = '';
  for (let m; depth < 6 && (m = INLINE.exec(text)); ) {
    out += mark(text.slice(0, m.index));
    text = text.slice(m.index + m[0].length);
    const more = (s, l = links) => inline(s, mark, l, depth + 1),
      href = m[4] ?? (/^http/.test(m[0]) ? m[0] : '');
    if (m[1]) out += '<code>' + mark(m[2].replace(/^ (.*\S.*) $/, '$1')) + '</code>';
    else if (href) {
      const label = m[3] ? more(m[3], false) : mark(m[0]);
      // A file of the project can be read here, but not opened.
      out +=
        links && /^https?:\/\//i.test(href)
          ? '<a href="' + esc(href) + '" title="' + esc(href) + '" target="_blank" rel="noopener noreferrer">' + label + '</a>'
          : label;
    } else if (m[5]) out += '<b>' + more(m[6]) + '</b>';
    else if (m[7]) out += '<i>' + more(m[8]) + '</i>';
    else if (m[9]) out += '<s>' + more(m[9]) + '</s>';
    else out += mark(m[10]);
  }
  return out + mark(text);
}
const ITEM = /^(\s*)([-*+•]|\d{1,9}[.)])(\s+|$)(.*)$/,
  RULE = /^\s{0,3}([-*_])(\s*\1){2,}\s*$/,
  FENCE = /^(\s*)(`{3,}|~{3,})([^`]*)$/,
  HEADING = /^\s{0,3}(#{1,6})\s+(.*?)\s*#*$/,
  COLUMNS = /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/;
const indent = (line) => /^\s*/.exec(line)[0].length;
const cells = (line) =>
  line
    .trim()
    .replace(/^\||(?<!\\)\|$/g, '')
    .split(/(?<!\\)\|/)
    .map((c) => c.trim().replaceAll('\\|', '|'));
function blocks(lines, mark, depth = 0) {
  const out = [];
  let i = 0;
  const starts = (line, next = '') =>
    FENCE.test(line) || HEADING.test(line) || RULE.test(line) || ITEM.test(line) || /^\s{0,3}>/.test(line) || (line.includes('|') && next.includes('|') && COLUMNS.test(next));
  while (i < lines.length) {
    const line = lines[i];
    let m;
    if (!line.trim()) i++;
    else if ((m = FENCE.exec(line))) {
      const body = [],
        ends = (l) => l.trim().length >= m[2].length && !l.trim().replaceAll(m[2][0], '');
      for (i++; i < lines.length && !ends(lines[i]); i++) body.push(lines[i].slice(Math.min(m[1].length, indent(lines[i]))));
      i++;
      out.push('<pre>' + mark(body.join('\n')) + '</pre>');
    } else if ((m = HEADING.exec(line))) {
      out.push('<p class="heading h' + m[1].length + '" role="heading" aria-level="' + Math.min(6, m[1].length + 2) + '">' + inline(m[2], mark) + '</p>');
      i++;
    } else if (RULE.test(line)) {
      out.push('<hr />');
      i++;
    } else if (line.includes('|') && lines[i + 1]?.includes('|') && COLUMNS.test(lines[i + 1])) {
      const head = cells(line),
        rows = [];
      for (i += 2; i < lines.length && lines[i].includes('|'); i++) rows.push(cells(lines[i]));
      const row = (all, tag) => '<tr>' + head.map((_, n) => '<' + tag + '>' + inline(all[n] || '', mark) + '</' + tag + '>').join('') + '</tr>';
      out.push('<div class="table" tabindex="0"><table><thead>' + row(head, 'th') + '</thead><tbody>' + rows.map((r) => row(r, 'td')).join('') + '</tbody></table></div>');
    } else if (/^\s{0,3}>/.test(line)) {
      const body = [];
      for (; i < lines.length && /^\s{0,3}>/.test(lines[i]); i++) body.push(lines[i].replace(/^\s{0,3}> ?/, ''));
      out.push('<blockquote>' + (depth < 6 ? blocks(body, mark, depth + 1) : mark(body.join('\n'))) + '</blockquote>');
    } else if ((m = ITEM.exec(line))) {
      const left = m[1].length,
        counts = /\d/.test(m[2]),
        first = parseInt(m[2]),
        all = [];
      // An item has the lines that are further in, and those that go on with its text.
      for (; i < lines.length; ) {
        const own = ITEM.exec(lines[i]);
        if (!own || RULE.test(lines[i]) || own[1].length > left + 1 || own[1].length < left || /\d/.test(own[2]) !== counts) break;
        const inner = own[1].length + own[2].length + Math.min(4, own[3].length || 1),
          body = [own[4]];
        for (i++; i < lines.length; i++) {
          const l = lines[i],
            blank = !l.trim();
          if (blank ? !(lines[i + 1]?.trim() && indent(lines[i + 1]) > left) : indent(l) <= left && (starts(l, lines[i + 1]) || !lines[i - 1].trim())) break;
          body.push(l.slice(Math.min(inner, indent(l))));
        }
        const check = /^\[([ xX])\]\s+/.exec(body[0]);
        if (check) body[0] = body[0].slice(check[0].length);
        const text = depth < 6 ? blocks(body, mark, depth + 1) : mark(body.join('\n'));
        all.push('<li>' + (check ? (check[1] === ' ' ? '☐ ' : '☑ ') : '') + text.replace(/^<p>([^]*?)<\/p>/, '$1') + '</li>');
        // A blank line between two items.
        let next = i;
        while (next < lines.length && !lines[next].trim()) next++;
        const then = next > i && ITEM.exec(lines[next] || '');
        if (then && then[1].length === left && /\d/.test(then[2]) === counts) i = next;
      }
      out.push((counts ? '<ol' + (first !== 1 ? ' start="' + first + '"' : '') + '>' : '<ul>') + all.join('') + (counts ? '</ol>' : '</ul>'));
    } else {
      const body = [line];
      for (i++; i < lines.length && lines[i].trim() && !starts(lines[i], lines[i + 1]); i++) body.push(lines[i]);
      out.push('<p>' + inline(body.join('\n'), mark) + '</p>');
    }
  }
  return out.join('');
}
/** Markup of a text with `q` highlighted. */
function rich(text, q = '') {
  const found = q && q.length <= 120 && new RegExp('(' + q.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + ')', 'ig');
  const mark = found
    ? (str) =>
        str
          .split(found)
          .map((v, i) => (i % 2 ? '<mark>' + esc(v) + '</mark>' : esc(v)))
          .join('')
    : esc;
  return blocks(String(text ?? '').replace(/\r\n?/g, '\n').split('\n'), mark);
}
/** The same for a line within other text: one paragraph stays in it. */
const words = (text) => rich(text).replace(/^<p>([^]*)<\/p>$/, (whole, one) => (one.includes('<p') ? whole : one));
/** The first lines of a text without its marks, where there is no room for more. */
const plain = (text) =>
  String(text ?? '')
    .replace(/^\s*(#{1,6}|>|[-*+])\s+/gm, '')
    .replace(/\*\*|`/g, '')
    .replace(/\s+/g, ' ')
    .trim();
/** A brief in two parts: what the human has to know, and what is below its first heading. */
function parts(text) {
  const at = text.search(/^#{1,6} /m);
  return at > 0 && text.slice(0, at).trim() ? [text.slice(0, at).trim(), text.slice(at)] : [text, ''];
}
