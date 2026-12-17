// Live Preview editor for the rust-vault web UI, built on CodeMirror 6.
// Markdown syntax is hidden and rendered in place, except where the selection touches it.
// Bundled to ../assets/rv-editor.js (global `RVEditor`) by `npm run build`.
import { EditorState, StateField, Compartment, Annotation, Transaction } from '@codemirror/state';
import {
  EditorView, Decoration, WidgetType, keymap, drawSelection, dropCursor, placeholder as cmPlaceholder,
  lineNumbers as cmLineNumbers, highlightSpecialChars,
} from '@codemirror/view';
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands';
import { syntaxTree, ensureSyntaxTree, HighlightStyle, syntaxHighlighting, indentUnit, indentOnInput, foldGutter, foldKeymap, codeFolding } from '@codemirror/language';
import { markdown, markdownLanguage, markdownKeymap } from '@codemirror/lang-markdown';
import { closeBrackets, closeBracketsKeymap, autocompletion, completionKeymap } from '@codemirror/autocomplete';
import { search, searchKeymap, highlightSelectionMatches, openSearchPanel } from '@codemirror/search';
import { tags as t } from '@lezer/highlight';

const External = Annotation.define();

// ---------- Widgets ----------
class LinkWidget extends WidgetType {
  constructor(label, target, resolved, open) { super(); this.label = label; this.target = target; this.resolved = resolved; this.open = open; }
  eq(o) { return o.label === this.label && o.target === this.target && o.resolved === this.resolved; }
  toDOM() {
    const a = document.createElement('span');
    a.className = 'cm-rv-wikilink' + (this.resolved ? '' : ' cm-rv-unresolved');
    a.textContent = this.label;
    a.title = this.target;
    a.addEventListener('mousedown', e => { e.preventDefault(); e.stopPropagation(); this.open(this.target, e); });
    return a;
  }
  ignoreEvent() { return true; }
}
class BulletWidget extends WidgetType {
  eq() { return true; }
  toDOM() { const s = document.createElement('span'); s.className = 'cm-rv-bullet'; s.textContent = '•'; return s; }
}
class CheckboxWidget extends WidgetType {
  constructor(checked) { super(); this.checked = checked; }
  eq(o) { return o.checked === this.checked; }
  toDOM(view) {
    const box = document.createElement('input');
    box.type = 'checkbox'; box.className = 'cm-rv-task'; box.checked = this.checked;
    box.addEventListener('mousedown', e => {
      e.preventDefault();
      const pos = view.posAtDOM(box);
      const ch = view.state.doc.sliceString(pos, pos + 3);
      if (!/^\[[ xX]\]$/.test(ch)) return;
      view.dispatch({ changes: { from: pos + 1, to: pos + 2, insert: this.checked ? ' ' : 'x' } });
    });
    return box;
  }
  ignoreEvent() { return true; }
}
class HrWidget extends WidgetType {
  eq() { return true; }
  toDOM() { const d = document.createElement('span'); d.className = 'cm-rv-hr'; return d; }
}
class PropsWidget extends WidgetType {
  constructor(entries) { super(); this.entries = entries; }
  eq(o) { return JSON.stringify(o.entries) === JSON.stringify(this.entries); }
  toDOM() {
    const box = document.createElement('div'); box.className = 'cm-rv-props';
    const head = document.createElement('div'); head.className = 'cm-rv-props-head'; head.textContent = 'Properties';
    box.appendChild(head);
    this.entries.forEach(([k, v]) => {
      const row = document.createElement('div'); row.className = 'cm-rv-prop';
      const kk = document.createElement('span'); kk.className = 'cm-rv-prop-k'; kk.textContent = k;
      const vv = document.createElement('span'); vv.className = 'cm-rv-prop-v'; vv.textContent = v || '—';
      row.append(kk, vv); box.appendChild(row);
    });
    return box;
  }
  ignoreEvent() { return false; }
}


// ---------- Images ----------
const IMG_RE = /\.(png|jpe?g|gif|svg|webp|avif|bmp)$/i;
class ImageWidget extends WidgetType {
  constructor(src, alt, width, sourcePos) { super(); this.src = src; this.alt = alt; this.width = width; this.sourcePos = sourcePos; }
  eq(o) { return o.src === this.src && o.alt === this.alt && o.width === this.width; }
  toDOM(view) {
    const wrap = document.createElement('span'); wrap.className = 'cm-rv-img-wrap';
    if (!this.src) { wrap.classList.add('cm-rv-img-missing'); wrap.textContent = 'Image not found: ' + this.alt; return wrap; }
    const img = document.createElement('img');
    img.className = 'cm-rv-img'; img.src = this.src; img.alt = this.alt; img.loading = 'lazy';
    if (this.width) img.style.width = this.width + 'px';
    img.addEventListener('error', () => { wrap.classList.add('cm-rv-img-missing'); wrap.textContent = 'Image not found: ' + this.alt; });
    img.addEventListener('load', () => view.requestMeasure());
    // Clicking the picture puts the cursor on its source so it can be edited.
    wrap.addEventListener('mousedown', e => {
      e.preventDefault();
      const pos = this.sourcePos != null ? this.sourcePos : view.posAtDOM(wrap);
      view.dispatch({ selection: { anchor: pos }, scrollIntoView: false }); view.focus();
    });
    wrap.appendChild(img);
    return wrap;
  }
  get estimatedHeight() { return 200; }
  ignoreEvent() { return true; }
}

// ---------- Tables ----------
const escHtml = s => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
// Minimal inline Markdown for table cells; input is escaped first, so only these tags can appear.
function inlineHtml(text) {
  let h = escHtml(text);
  h = h.replace(/`([^`]+)`/g, '<code>$1</code>')
    .replace(/\[\[([^\]|#]+)(#[^\]|]*)?(?:\|([^\]]+))?\]\]/g, (m, t, sub, alias) => '<span class="cm-rv-wikilink" data-target="' + t + (sub || '') + '">' + (alias || t + (sub || '')) + '</span>')
    .replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, '<span class="cm-rv-link" data-url="$2">$1</span>')
    .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>').replace(/__([^_]+)__/g, '<strong>$1</strong>')
    .replace(/\*([^*]+)\*/g, '<em>$1</em>').replace(/(^|\W)_([^_]+)_(?=\W|$)/g, '$1<em>$2</em>')
    .replace(/~~([^~]+)~~/g, '<del>$1</del>').replace(/==([^=]+)==/g, '<mark>$1</mark>');
  return h;
}
// Split a table row into cells with their source offsets (respects escaped pipes).
function splitRow(text, base) {
  const cells = []; let start = 0, i = 0;
  const t = text;
  let s0 = 0, e0 = t.length;
  while (s0 < e0 && /\s/.test(t[s0])) s0++;
  while (e0 > s0 && /\s/.test(t[e0 - 1])) e0--;
  if (t[s0] === '|') s0++;
  if (e0 > s0 && t[e0 - 1] === '|' && t[e0 - 2] !== '\\') e0--;
  start = s0;
  for (i = s0; i <= e0; i++) {
    if (i === e0 || (t[i] === '|' && t[i - 1] !== '\\')) {
      const raw = t.slice(start, i);
      const lead = raw.length - raw.trimStart().length;
      cells.push({ text: raw.trim().replace(/\\\|/g, '|'), pos: base + start + lead });
      start = i + 1;
    }
  }
  return cells;
}
class TableWidget extends WidgetType {
  constructor(rows, aligns, srcKey, opts) { super(); this.rows = rows; this.aligns = aligns; this.srcKey = srcKey; this.opts = opts; }
  eq(o) { return o.srcKey === this.srcKey; }
  toDOM(view) {
    const wrap = document.createElement('div'); wrap.className = 'cm-rv-table-wrap';
    const table = document.createElement('table'); table.className = 'cm-rv-table';
    this.rows.forEach((row, ri) => {
      const tr = document.createElement('tr');
      const n = Math.max(this.aligns.length, row.length);
      for (let ci = 0; ci < n; ci++) {
        const cell = row[ci];
        const el = document.createElement(ri === 0 ? 'th' : 'td');
        if (this.aligns[ci]) el.style.textAlign = this.aligns[ci];
        el.innerHTML = cell ? inlineHtml(cell.text) : '';
        if (cell) el.dataset.pos = cell.pos;
        tr.appendChild(el);
      }
      table.appendChild(tr);
    });
    wrap.appendChild(table);
    wrap.addEventListener('mousedown', e => {
      const link = e.target.closest('[data-target],[data-url]');
      if (link && this.opts) {
        e.preventDefault();
        if (link.dataset.target && this.opts.openLink) { this.opts.openLink(link.dataset.target, e); return; }
        if (link.dataset.url && this.opts.openUrl) { this.opts.openUrl(link.dataset.url, e); return; }
      }
      const cell = e.target.closest('[data-pos]');
      e.preventDefault();
      const pos = cell ? +cell.dataset.pos : view.posAtDOM(wrap);
      view.dispatch({ selection: { anchor: pos } }); view.focus();
    });
    return wrap;
  }
  get estimatedHeight() { return 36 * this.rows.length; }
  ignoreEvent() { return true; }
}


// ---------- Callouts ----------
const CALLOUTS = {
  note: ['edit', 'blue'], abstract: ['assignment', 'teal'], summary: ['assignment', 'teal'], tldr: ['assignment', 'teal'],
  info: ['info', 'blue'], todo: ['check_circle', 'blue'], tip: ['local_fire_department', 'cyan'], hint: ['local_fire_department', 'cyan'],
  important: ['local_fire_department', 'cyan'], success: ['check', 'green'], check: ['check', 'green'], done: ['check', 'green'],
  question: ['help', 'orange'], help: ['help', 'orange'], faq: ['help', 'orange'], warning: ['warning', 'orange'],
  caution: ['warning', 'orange'], attention: ['warning', 'orange'], failure: ['close', 'red'], fail: ['close', 'red'],
  missing: ['close', 'red'], danger: ['bolt', 'red'], error: ['bolt', 'red'], bug: ['bug_report', 'red'],
  example: ['list', 'purple'], quote: ['format_quote', 'gray'], cite: ['format_quote', 'gray'],
};
const CALLOUT_RE = /^\s*>\s*\[!([\w-]+)\]([+-]?)\s*(.*)$/;
// Body lines -> HTML: paragraphs, bullet/numbered/task lists, inline Markdown.
function blockHtml(lines) {
  let html = '', list = null;
  const close = () => { if (list) { html += '</' + list + '>'; list = null; } };
  let para = [];
  const flush = () => { if (para.length) { html += '<p>' + para.map(inlineHtml).join('<br>') + '</p>'; para = []; } };
  lines.forEach(l => {
    let m;
    if (!l.trim()) { flush(); close(); return; }
    if ((m = l.match(/^\s*[-*+]\s+\[( |x|X)\]\s+(.*)$/))) { flush(); if (list !== 'ul') { close(); html += '<ul class="cm-rv-tasks">'; list = 'ul'; } html += '<li><input type="checkbox" disabled' + (m[1] !== ' ' ? ' checked' : '') + '> ' + inlineHtml(m[2]) + '</li>'; return; }
    if ((m = l.match(/^\s*[-*+]\s+(.*)$/))) { flush(); if (list !== 'ul') { close(); html += '<ul>'; list = 'ul'; } html += '<li>' + inlineHtml(m[1]) + '</li>'; return; }
    if ((m = l.match(/^\s*\d+[.)]\s+(.*)$/))) { flush(); if (list !== 'ol') { close(); html += '<ol>'; list = 'ol'; } html += '<li>' + inlineHtml(m[1]) + '</li>'; return; }
    if ((m = l.match(/^(#{1,6})\s+(.*)$/))) { flush(); close(); html += '<h' + m[1].length + '>' + inlineHtml(m[2]) + '</h' + m[1].length + '>'; return; }
    close(); para.push(l);
  });
  flush(); close();
  return html;
}
// Clicks inside rendered blocks: links open, anything else puts the cursor on the source.
function blockMouse(wrap, view, opts, pos) {
  wrap.addEventListener('mousedown', e => {
    if (e.target.closest('.cm-rv-noedit')) return;
    const link = e.target.closest('[data-target],[data-url]');
    e.preventDefault();
    if (link && opts) {
      if (link.dataset.target && opts.openLink) { opts.openLink(link.dataset.target, e); return; }
      if (link.dataset.url && opts.openUrl) { opts.openUrl(link.dataset.url, e); return; }
    }
    view.dispatch({ selection: { anchor: pos() } }); view.focus();
  });
}
class CalloutWidget extends WidgetType {
  constructor(type, fold, title, body, srcKey, opts) { super(); Object.assign(this, { type, fold, title, body, srcKey, opts }); }
  eq(o) { return o.srcKey === this.srcKey; }
  toDOM(view) {
    const [icon, color] = CALLOUTS[this.type] || CALLOUTS.note;
    const box = document.createElement('div');
    box.className = 'cm-rv-callout cm-rv-callout-' + color + (this.fold === '-' ? ' is-collapsed' : '');
    box.dataset.callout = this.type;
    const head = document.createElement('div'); head.className = 'cm-rv-callout-title';
    head.innerHTML = '<span class="material-symbols-outlined cm-rv-callout-icon">' + icon + '</span><span class="cm-rv-callout-text">' +
      (this.title ? inlineHtml(this.title) : escHtml(this.type.charAt(0).toUpperCase() + this.type.slice(1))) + '</span>' +
      (this.fold ? '<span class="material-symbols-outlined cm-rv-callout-fold cm-rv-noedit">expand_more</span>' : '');
    const body = document.createElement('div'); body.className = 'cm-rv-callout-body'; body.innerHTML = blockHtml(this.body);
    box.append(head, body);
    if (this.fold) head.querySelector('.cm-rv-callout-fold').addEventListener('mousedown', e => { e.preventDefault(); e.stopPropagation(); box.classList.toggle('is-collapsed'); view.requestMeasure(); });
    blockMouse(box, view, this.opts, () => view.posAtDOM(box));
    return box;
  }
  ignoreEvent() { return true; }
}

// ---------- Embeds: notes, PDFs, audio, video ----------
const PDF_RE = /\.pdf$/i, AUDIO_RE = /\.(mp3|wav|m4a|ogg|flac|webm)$/i, VIDEO_RE = /\.(mp4|mov|mkv|ogv)$/i;
class EmbedWidget extends WidgetType {
  constructor(target, section, opts) { super(); this.target = target; this.section = section; this.opts = opts; }
  eq(o) { return o.target === this.target && o.section === this.section; }
  toDOM(view) {
    const box = document.createElement('div'); box.className = 'cm-rv-embed-box';
    const t = this.target;
    if (PDF_RE.test(t) || AUDIO_RE.test(t) || VIDEO_RE.test(t)) {
      const src = this.opts.resolveAsset ? this.opts.resolveAsset(t, true) : null;
      if (!src) { box.classList.add('cm-rv-img-missing'); box.textContent = 'File not found: ' + t; return box; }
      const el = document.createElement(PDF_RE.test(t) ? 'iframe' : AUDIO_RE.test(t) ? 'audio' : 'video');
      el.src = src + (PDF_RE.test(t) && this.section ? '#' + this.section : ''); el.className = 'cm-rv-media cm-rv-noedit';
      if (el.tagName !== 'IFRAME') el.controls = true;
      box.appendChild(el); return box;
    }
    const head = document.createElement('div'); head.className = 'cm-rv-embed-head';
    head.innerHTML = '<span class="cm-rv-embed-name">' + escHtml(t + (this.section ? ' › ' + this.section.replace(/^\^/, '') : '')) + '</span>' +
      '<span class="material-symbols-outlined cm-rv-embed-open" title="Open">open_in_new</span>';
    head.querySelector('.cm-rv-embed-open').addEventListener('mousedown', e => { e.preventDefault(); e.stopPropagation(); this.opts.openLink && this.opts.openLink(t + (this.section ? '#' + this.section : ''), e); });
    const body = document.createElement('div'); body.className = 'cm-rv-embed-body'; body.textContent = 'Loading…';
    box.append(head, body);
    const render = this.opts.renderEmbed;
    if (!render) body.textContent = '';
    else Promise.resolve(render(t, this.section)).then(html => {
      if (html == null) { box.classList.add('cm-rv-embed-missing'); body.textContent = '“' + t + '” is not created yet. Click to create it.'; body.onmousedown = e => { e.preventDefault(); this.opts.openLink && this.opts.openLink(t, e); }; }
      else { body.innerHTML = html || '<p class="cm-rv-embed-empty">Empty note</p>'; }
      view.requestMeasure();
    }).catch(err => { body.textContent = String(err && err.message || err); });
    blockMouse(box, view, this.opts, () => view.posAtDOM(box));
    return box;
  }
  get estimatedHeight() { return 160; }
  ignoreEvent() { return true; }
}

// Fenced code blocks the host renders itself (```base). The host fills the box.
class CodeBlockWidget extends WidgetType {
  constructor(lang, code, opts) { super(); this.lang = lang; this.code = code; this.opts = opts; }
  eq(o) { return o.lang === this.lang && o.code === this.code; }
  toDOM(view) {
    const box = document.createElement('div'); box.className = 'cm-rv-codewidget cm-rv-codewidget-' + this.lang;
    try { this.opts.renderCodeBlock(this.lang, this.code, box); } catch (e) { box.textContent = String(e && e.message || e); }
    blockMouse(box, view, this.opts, () => view.posAtDOM(box));
    return box;
  }
  get estimatedHeight() { return 240; }
  ignoreEvent() { return true; }
}

const hide = Decoration.replace({});
const mark = cls => Decoration.mark({ class: cls });
const line = cls => Decoration.line({ class: cls });

function parseFrontmatter(doc) {
  if (!doc.startsWith('---\n')) return null;
  const end = doc.indexOf('\n---', 4);
  if (end < 0) return null;
  const after = doc.indexOf('\n', end + 4);
  const to = after < 0 ? doc.length : after;
  if (doc.slice(end + 4, to).trim()) return null;
  const entries = [];
  doc.slice(4, end).split('\n').forEach(l => {
    const kv = l.match(/^([\w.-]+):\s*(.*)$/);
    if (kv) entries.push([kv[1], kv[2].replace(/^\[|\]$/g, '')]);
    else if (/^\s*-\s+/.test(l) && entries.length) {
      const last = entries[entries.length - 1];
      last[1] += (last[1] ? ', ' : '') + l.replace(/^\s*-\s+/, '');
    }
  });
  return { to, entries };
}

// ---------- Live Preview decorations ----------
function buildDecorations(state, opts) {
  const tree = ensureSyntaxTree(state, state.doc.length, 250) || syntaxTree(state);
  const doc = state.doc, text = doc.toString();
  const ranges = state.selection.ranges;
  const touches = (from, to) => ranges.some(r => r.from <= to && r.to >= from);
  const lineTouched = pos => { const l = doc.lineAt(pos); return touches(l.from, l.to); };
  const out = [], reps = [];
  const isRep = deco => deco === hide || !!(deco.spec && deco.spec.widget);
  const add = (from, to, deco) => { if (to < from) return; (isRep(deco) ? reps : out).push(deco.range(from, to)); };
  // Wikilink spans are found first so the Markdown parser's view of "[[x]]" as a link is ignored.
  const wikiSpans = [];
  { const wl = /\[\[[^\]\n]+\]\]/g; let w; while ((w = wl.exec(text))) wikiSpans.push([w.index, w.index + w[0].length]); }
  const inWiki = (from, to) => wikiSpans.some(([a, b]) => from < b && to > a);
  const blockSpans = []; // ranges already rendered as a block widget
  const addLine = (pos, cls) => out.push(line(cls).range(doc.lineAt(pos).from));
  const codeSpans = [];

  // Front matter becomes a properties box unless the cursor is inside it.
  const fm = parseFrontmatter(text);
  let fmTo = -1;
  if (fm) {
    fmTo = fm.to;
    if (!touches(0, fm.to)) add(0, fm.to, Decoration.replace({ widget: new PropsWidget(fm.entries), block: true }));
    else for (let p = 0; p <= fm.to;) { const l = doc.lineAt(p); addLine(l.from, 'cm-rv-fm'); p = l.to + 1; }
  }

  tree.iterate({
    enter(node) {
      if (node.from < fmTo) return node.to > fmTo; // skip nodes inside front matter
      const name = node.name, parent = node.node.parent;
      let m;
      if ((m = /^ATXHeading(\d)$/.exec(name))) { addLine(node.from, 'cm-rv-h cm-rv-h' + m[1]); return; }
      if ((m = /^SetextHeading(\d)$/.exec(name))) { addLine(node.from, 'cm-rv-h cm-rv-h' + m[1]); return; }
      switch (name) {
        case 'HeaderMark':
          if (parent && /^ATXHeading/.test(parent.name) && !lineTouched(node.from)) {
            const after = text[node.to] === ' ' ? node.to + 1 : node.to;
            if (node.from === doc.lineAt(node.from).from) add(node.from, after, hide); else add(node.from - (text[node.from - 1] === ' ' ? 1 : 0), node.to, hide);
          } else add(node.from, node.to, mark('cm-rv-mark'));
          return;
        case 'Emphasis': add(node.from, node.to, mark('cm-rv-em')); return;
        case 'StrongEmphasis': add(node.from, node.to, mark('cm-rv-strong')); return;
        case 'Strikethrough': add(node.from, node.to, mark('cm-rv-strike')); return;
        case 'EmphasisMark': case 'StrikethroughMark':
          if (parent && !touches(parent.from, parent.to)) add(node.from, node.to, hide); else add(node.from, node.to, mark('cm-rv-mark'));
          return;
        case 'InlineCode':
          codeSpans.push([node.from, node.to]);
          add(node.from, node.to, mark('cm-rv-code'));
          return;
        case 'CodeMark':
          if (parent && parent.name === 'InlineCode') {
            if (!touches(parent.from, parent.to)) add(node.from, node.to, hide); else add(node.from, node.to, mark('cm-rv-mark'));
          }
          return;
        case 'FencedCode': case 'CodeBlock': {
          codeSpans.push([node.from, node.to]);
          if (name === 'FencedCode' && opts.renderCodeBlock && !touches(node.from, node.to)) {
            const info = node.node.getChild('CodeInfo'), lang = info ? doc.sliceString(info.from, info.to).trim().toLowerCase() : '';
            const marks = node.node.getChildren('CodeMark');
            if ((opts.codeBlockLangs || []).includes(lang) && marks.length >= 2) {
              const firstL = doc.lineAt(node.from), lastL = doc.lineAt(node.to);
              const body = doc.sliceString(doc.line(firstL.number + 1 <= lastL.number ? firstL.number + 1 : firstL.number).from, marks[marks.length - 1].from);
              add(firstL.from, lastL.to, Decoration.replace({ widget: new CodeBlockWidget(lang, body, opts), block: true }));
              blockSpans.push([firstL.from, lastL.to]);
              return false;
            }
          }
          const first = doc.lineAt(node.from).number, last = doc.lineAt(node.to).number;
          for (let i = first; i <= last; i++) {
            const l = doc.line(i);
            addLine(l.from, 'cm-rv-codeblock' + (i === first ? ' cm-rv-codeblock-begin' : '') + (i === last ? ' cm-rv-codeblock-end' : ''));
          }
          if (name === 'FencedCode' && !touches(node.from, node.to)) {
            // Fence lines fade out; the language label stays readable.
            node.node.getChildren('CodeMark').forEach(cm => add(cm.from, cm.to, mark('cm-rv-fence')));
          }
          return false;
        }
        case 'Link': case 'Image': {
          if (inWiki(node.from, node.to)) return false;
          const marks = node.node.getChildren('LinkMark');
          const url = node.node.getChild('URL');
          if (marks.length < 2 || !url) return false;
          const textFrom = marks[0].to, textTo = marks[1].from;
          if (name === 'Image') {
            const rawAlt = doc.sliceString(textFrom, textTo);
            const wm = rawAlt.match(/^(.*?)\|(\d+)(?:x\d+)?$/);
            const alt = wm ? wm[1] : rawAlt, width = wm ? +wm[2] : 0;
            const src = opts.resolveAsset ? opts.resolveAsset(doc.sliceString(url.from, url.to), false) : doc.sliceString(url.from, url.to);
            const widget = new ImageWidget(src, alt, width, node.from);
            if (!touches(node.from, node.to)) add(node.from, node.to, Decoration.replace({ widget }));
            else { add(url.from, url.to, mark('cm-rv-url')); out.push(Decoration.widget({ widget, side: 1 }).range(node.to)); }
            return false;
          }
          if (!touches(node.from, node.to)) {
            add(node.from, textFrom, hide);
            add(textTo, node.to, hide);
            if (textTo > textFrom) out.push(Decoration.mark({ class: 'cm-rv-link', attributes: { 'data-url': url ? doc.sliceString(url.from, url.to) : '' } }).range(textFrom, textTo));
          } else {
            add(textFrom, textTo, mark('cm-rv-link-src'));
            if (url) add(url.from, url.to, mark('cm-rv-url'));
          }
          return false;
        }
        case 'Table': {
          const first = doc.lineAt(node.from), last = doc.lineAt(Math.max(node.from, node.to - 1));
          if (touches(first.from, last.to)) {
            for (let i = first.number; i <= last.number; i++) addLine(doc.line(i).from, 'cm-rv-table-src');
            return false;
          }
          const rows = [], aligns = [];
          for (let i = first.number; i <= last.number; i++) {
            const l = doc.line(i);
            const cells = splitRow(l.text, l.from);
            if (i === first.number + 1 && cells.every(c => /^:?-+:?$/.test(c.text))) {
              cells.forEach(c => aligns.push(/^:-+:$/.test(c.text) ? 'center' : /-:$/.test(c.text) ? 'right' : /^:-/.test(c.text) ? 'left' : ''));
              continue;
            }
            rows.push(cells);
          }
          const key = doc.sliceString(first.from, last.to);
          add(first.from, last.to, Decoration.replace({ widget: new TableWidget(rows, aligns, key, opts), block: true }));
          return false;
        }
        case 'URL': if (!parent || parent.name !== 'Link') add(node.from, node.to, mark('cm-rv-link-bare')); return;
        case 'Blockquote': {
          const firstL = doc.lineAt(node.from), lastL = doc.lineAt(Math.max(node.from, node.to - (text[node.to - 1] === '\n' ? 1 : 0)));
          const first = firstL.number, last = lastL.number;
          const cm = firstL.text.match(CALLOUT_RE);
          if (cm) {
            const type = cm[1].toLowerCase();
            if (!touches(firstL.from, lastL.to)) {
              const body = [];
              for (let i = first + 1; i <= last; i++) body.push(doc.line(i).text.replace(/^\s*>\s?/, ''));
              add(firstL.from, lastL.to, Decoration.replace({ widget: new CalloutWidget(type, cm[2], cm[3].trim(), body, doc.sliceString(firstL.from, lastL.to), opts), block: true }));
              blockSpans.push([firstL.from, lastL.to]);
              return false;
            }
            const color = (CALLOUTS[type] || CALLOUTS.note)[1];
            for (let i = first; i <= last; i++) addLine(doc.line(i).from, 'cm-rv-quote cm-rv-callout-src cm-rv-callout-' + color);
            return;
          }
          for (let i = first; i <= last; i++) addLine(doc.line(i).from, 'cm-rv-quote');
          return;
        }
        case 'QuoteMark':
          if (!lineTouched(node.from)) add(node.from, text[node.to] === ' ' ? node.to + 1 : node.to, hide); else add(node.from, node.to, mark('cm-rv-mark'));
          return;
        case 'HorizontalRule':
          if (!lineTouched(node.from)) add(node.from, node.to, Decoration.replace({ widget: new HrWidget() }));
          return;
        case 'ListMark': {
          const item = parent, task = item && item.getChild('Task');
          const ordered = item && item.parent && item.parent.name === 'OrderedList';
          if (task) { if (!lineTouched(node.from)) add(node.from, text[node.to] === ' ' ? node.to + 1 : node.to, hide); return; }
          if (!ordered && !lineTouched(node.from)) add(node.from, node.to, Decoration.replace({ widget: new BulletWidget() }));
          else add(node.from, node.to, mark('cm-rv-listmark'));
          return;
        }
        case 'TaskMarker': {
          const checked = /x/i.test(doc.sliceString(node.from, node.to));
          if (!touches(node.from, node.to)) add(node.from, node.to, Decoration.replace({ widget: new CheckboxWidget(checked) }));
          if (checked) { const l = doc.lineAt(node.from); add(node.to, l.to, mark('cm-rv-done')); }
          return;
        }
      }
    },
  });

  const inCode = (from, to) => codeSpans.some(([a, b]) => from < b && to > a);
  // Wikilinks, tags and ==highlights== are not part of CommonMark: match them per line.
  for (let i = 1; i <= doc.lines; i++) {
    const l = doc.line(i);
    if (l.from < fmTo || blockSpans.some(([a, b]) => l.from >= a && l.to <= b)) continue;
    const s = l.text;
    let m;
    const wl = /(!?)\[\[([^\]\n|#]+)(#[^\]\n|]*)?(?:\|([^\]\n]+))?\]\]/g;
    while ((m = wl.exec(s))) {
      const from = l.from + m.index, to = from + m[0].length;
      if (inCode(from, to)) continue;
      const target = m[2].trim();
      if (m[1]) {
        const alias = (m[4] || '').trim(), wmatch = alias.match(/^(\d+)(?:x\d+)?$/);
        if (IMG_RE.test(target)) {
          const src = opts.resolveAsset ? opts.resolveAsset(target, true) : target;
          const widget = new ImageWidget(src, wmatch ? target : (alias || target), wmatch ? +wmatch[1] : 0, from);
          if (!touches(from, to)) add(from, to, Decoration.replace({ widget }));
          else { add(from, to, mark('cm-rv-embed')); out.push(Decoration.widget({ widget, side: 1 }).range(to)); }
        } else {
          // A whole-line embed renders the note (or PDF / audio / video) in place of its source. One that
          // shares its line (in a list item, or mid-sentence) keeps its source and renders below the line.
          const whole = s.trim() === m[0];
          const widget = new EmbedWidget(target, (m[3] || '').slice(1), opts);
          if (!whole) { add(from, to, mark('cm-rv-embed')); out.push(Decoration.widget({ widget, block: true, side: 1 }).range(l.to)); }
          else if (!touches(l.from, l.to)) add(l.from, l.to, Decoration.replace({ widget, block: true }));
          else { add(from, to, mark('cm-rv-embed')); out.push(Decoration.widget({ widget, block: true, side: 1 }).range(l.to)); }
        }
        continue;
      }
      if (!touches(from, to)) {
        const label = (m[4] || (target + (m[3] || ''))).trim();
        add(from, to, Decoration.replace({ widget: new LinkWidget(label, target + (m[3] || ''), opts.resolveLink ? opts.resolveLink(target) : true, opts.openLink) }));
      } else {
        add(from, from + 2, mark('cm-rv-mark')); add(to - 2, to, mark('cm-rv-mark'));
        add(from + 2, to - 2, mark('cm-rv-link-src'));
      }
    }
    const tag = /(^|[\s(])(#[\p{L}\p{N}_/-]*[\p{L}_/-][\p{L}\p{N}_/-]*)/gu;
    while ((m = tag.exec(s))) {
      const from = l.from + m.index + m[1].length, to = from + m[2].length;
      if (!inCode(from, to)) add(from, to, mark('cm-rv-tag'));
    }
    const hl = /==([^=\n]+)==/g;
    while ((m = hl.exec(s))) {
      const from = l.from + m.index, to = from + m[0].length;
      if (inCode(from, to)) continue;
      add(from + 2, to - 2, mark('cm-rv-hl'));
      if (!touches(from, to)) { add(from, from + 2, hide); add(to - 2, to, hide); } else { add(from, from + 2, mark('cm-rv-mark')); add(to - 2, to, mark('cm-rv-mark')); }
    }
  }
  // Hidden/replaced ranges must not overlap: keep the earliest (then the widest) and drop collisions.
  reps.sort((a, b) => a.from - b.from || (b.to - b.from) - (a.to - a.from));
  let replEnd = -1;
  for (const r of reps) {
    if (r.from < replEnd || (r.from === replEnd && r.from === r.to)) continue;
    out.push(r); replEnd = Math.max(replEnd, r.to);
  }
  return Decoration.set(out, true);
}

function livePreview(opts) {
  return StateField.define({
    create: state => buildDecorations(state, opts),
    update(decos, tr) {
      if (tr.docChanged || tr.selection || tr.effects.length || syntaxTree(tr.startState) !== syntaxTree(tr.state)) return buildDecorations(tr.state, opts);
      return decos;
    },
    provide: f => EditorView.decorations.from(f),
  });
}

const highlight = HighlightStyle.define([
  { tag: t.heading, fontWeight: '700' },
  { tag: t.emphasis, fontStyle: 'italic' },
  { tag: t.strong, fontWeight: '700' },
  { tag: t.strikethrough, textDecoration: 'line-through' },
  { tag: t.link, color: 'var(--rv-link)' },
  { tag: t.url, color: 'var(--rv-faint)' },
  { tag: t.monospace, fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace', fontSize: '0.9em' },
  { tag: t.processingInstruction, color: 'var(--rv-faint)' },
  { tag: t.quote, color: 'var(--rv-muted)' },
  { tag: t.meta, color: 'var(--rv-faint)' },
]);

// [[ completion: suggest note names.
function wikiCompletion(opts) {
  return ctx => {
    const before = ctx.matchBefore(/\[\[[^\]\n]*/);
    if (!before || !opts.listNotes) return null;
    const notes = opts.listNotes();
    return {
      from: before.from + 2,
      options: notes.map(n => ({ label: n.label, detail: n.detail || '', apply: (view, c, from, to) => {
        const close = view.state.sliceDoc(to, to + 2) === ']]' ? '' : ']]';
        view.dispatch({ changes: { from, to, insert: n.label + close }, selection: { anchor: from + n.label.length + 2 } });
      } })),
      validFor: /^[^\]\n]*$/,
    };
  };
}

// "/" commands: at the start of a line or after a space, list the host's commands; picking one
// removes the "/query" text and runs the command.
function slashCompletion(opts) {
  return ctx => {
    if (!opts.slashCommands) return null;
    const m = ctx.matchBefore(/\/[^\/\n]{0,40}/);
    if (!m) return null;
    const prev = m.from > 0 ? ctx.state.sliceDoc(m.from - 1, m.from) : '';
    if (prev && !/\s/.test(prev)) return null;
    // Not inside code.
    const node = syntaxTree(ctx.state).resolveInner(m.from, 1);
    for (let n = node; n; n = n.parent) if (/^(FencedCode|CodeBlock|InlineCode|CodeText)$/.test(n.name)) return null;
    const cmds = opts.slashCommands();
    if (!cmds || !cmds.length) return null;
    return {
      from: m.from + 1,
      options: cmds.map(c => ({ label: c.label, detail: c.hotkey || '', type: 'rv-slash', apply: (view, _c, from, to) => {
        view.dispatch({ changes: { from: from - 1, to, insert: '' }, selection: { anchor: from - 1 } });
        setTimeout(() => c.run(), 0);
      } })),
      validFor: /^[^\/\n]*$/,
    };
  };
}

export function create(parent, opts = {}) {
  const liveC = new Compartment(), lnC = new Compartment(), brC = new Compartment(), attrC = new Compartment(), tabC = new Compartment(), clsC = new Compartment();
  // Classes on the editor element must come from a facet: CodeMirror rewrites the class list itself.
  const editorClass = () => EditorView.editorAttributes.of({ class: 'cm-rv' + (cfg.live ? ' cm-rv-live' : '') });
  let cfg = Object.assign({ live: true, lineNumbers: false, closeBrackets: true, spellcheck: false, rtl: false, tabSize: 4, indentTabs: true, wrapMarkdown: true }, opts);

  const wrapInput = EditorView.inputHandler.of((view, from, to, text) => {
    if (!cfg.wrapMarkdown || from === to || !['*', '_', '~', '=', '`'].includes(text)) return false;
    const sel = view.state.sliceDoc(from, to);
    view.dispatch({ changes: { from, to, insert: text + sel + text }, selection: { anchor: from + 1, head: to + 1 } });
    return true;
  });
  const events = EditorView.domEventHandlers({
    mousedown(e, view) {
      const a = e.target.closest && e.target.closest('.cm-rv-link[data-url]');
      if (!a || e.button !== 0) return false;
      e.preventDefault();
      if (opts.openUrl) opts.openUrl(a.dataset.url, e);
      return true;
    },
    paste(e, view) {
      const html = e.clipboardData && e.clipboardData.getData('text/html');
      if (!html || !opts.pasteHtml) return false;
      const md = opts.pasteHtml(html); if (md == null) return false;
      e.preventDefault();
      view.dispatch(view.state.replaceSelection(md));
      return true;
    },
    wheel(e) {
      if (!(e.ctrlKey || e.metaKey) || !opts.wheelZoom) return false;
      if (opts.wheelZoom(e.deltaY < 0 ? 1 : -1) === false) return false;
      e.preventDefault(); return true;
    },
    focus() { opts.onFocus && opts.onFocus(); return false; },
    blur() { opts.onBlur && opts.onBlur(); return false; },
  });
  const listener = EditorView.updateListener.of(u => {
    const external = u.transactions.some(tr => tr.annotation(External));
    if (u.docChanged && !external && opts.onChange) opts.onChange(u.state.doc.toString());
    if ((u.selectionSet || u.docChanged) && opts.onSelection) { const r = u.state.selection.main; opts.onSelection(r.from, r.to); }
  });

  const extensions = () => [
    history(),
    drawSelection(), dropCursor(), highlightSpecialChars(), indentOnInput(),
    EditorView.lineWrapping,
    markdown({ base: markdownLanguage, addKeymap: true }),
    syntaxHighlighting(highlight),
    highlightSelectionMatches(),
    search({ top: true }),
    autocompletion({ override: [wikiCompletion(opts), slashCompletion(opts)], icons: false }),
    codeFolding({ placeholderDOM: () => { const s = document.createElement('span'); s.className = 'cm-rv-folded'; s.textContent = '…'; return s; } }),
    foldGutter({ markerDOM: open => { const s = document.createElement('span'); s.className = 'material-symbols-outlined cm-rv-fold' + (open ? '' : ' is-closed'); s.textContent = open ? 'expand_more' : 'chevron_right'; return s; } }),
    keymap.of([...foldKeymap, ...closeBracketsKeymap, ...completionKeymap, ...searchKeymap, ...markdownKeymap, ...historyKeymap, ...defaultKeymap, indentWithTab]),
    liveC.of(cfg.live ? livePreview(opts) : []),
    clsC.of(editorClass()),
    lnC.of(cfg.lineNumbers ? cmLineNumbers() : []),
    brC.of(cfg.closeBrackets ? closeBrackets() : []),
    attrC.of(EditorView.contentAttributes.of({ spellcheck: cfg.spellcheck ? 'true' : 'false', dir: cfg.rtl ? 'rtl' : 'auto', autocorrect: 'off', autocapitalize: 'off' })),
    tabC.of([EditorState.tabSize.of(cfg.tabSize), indentUnit.of(cfg.indentTabs ? '\t' : ' '.repeat(cfg.tabSize))]),
    cmPlaceholder(opts.placeholder || ''),
    wrapInput, events, listener,
    EditorView.theme({}, { dark: false }),
  ];

  const initDoc = opts.doc || '', initFm = parseFrontmatter(initDoc), initAt = initFm ? Math.min(initDoc.length, initFm.to + 1) : 0;
  const view = new EditorView({ parent, state: EditorState.create({ doc: initDoc, selection: { anchor: initAt }, extensions: extensions() }) });

  const api = {
    view,
    getDoc: () => view.state.doc.toString(),
    // A new document: fresh undo history, no change callback.
    setDoc(text) {
      if (text === view.state.doc.toString()) return;
      // Start the cursor at the body, after any front matter, so properties show as properties.
      const fm = parseFrontmatter(text), at = fm ? Math.min(text.length, fm.to + 1) : 0;
      view.setState(EditorState.create({ doc: text, selection: { anchor: at }, extensions: extensions() }));
      if (opts.onSelection) opts.onSelection(at, at);
    },
    // Edit as if typed: undoable, fires onChange.
    replace(from, to, text, selFrom, selTo) {
      const len = view.state.doc.length;
      from = Math.max(0, Math.min(from, len)); to = Math.max(from, Math.min(to, len));
      const spec = { changes: { from, to, insert: text }, userEvent: 'input', scrollIntoView: true };
      if (selFrom !== undefined) {
        const newLen = len - (to - from) + text.length;
        spec.selection = { anchor: Math.min(selFrom, newLen), head: Math.min(selTo === undefined ? selFrom : selTo, newLen) };
      }
      view.dispatch(spec);
    },
    setSelection(a, b, scroll = true) {
      const len = view.state.doc.length;
      view.dispatch({ selection: { anchor: Math.min(a, len), head: Math.min(b === undefined ? a : b, len) }, scrollIntoView: scroll, annotations: External.of(true) });
    },
    getSelection: () => { const r = view.state.selection.main; return [r.from, r.to]; },
    focus: () => view.focus(),
    hasFocus: () => view.hasFocus,
    configure(next) {
      cfg = Object.assign(cfg, next);
      view.dispatch({ effects: [
        liveC.reconfigure(cfg.live ? livePreview(opts) : []),
        clsC.reconfigure(editorClass()),
        lnC.reconfigure(cfg.lineNumbers ? cmLineNumbers() : []),
        brC.reconfigure(cfg.closeBrackets ? closeBrackets() : []),
        attrC.reconfigure(EditorView.contentAttributes.of({ spellcheck: cfg.spellcheck ? 'true' : 'false', dir: cfg.rtl ? 'rtl' : 'auto', autocorrect: 'off', autocapitalize: 'off' })),
        tabC.reconfigure([EditorState.tabSize.of(cfg.tabSize), indentUnit.of(cfg.indentTabs ? '\t' : ' '.repeat(cfg.tabSize))]),
      ] });
    },
    // Re-run decorations (e.g. after the note list changes, to refresh link resolution).
    refresh() { view.dispatch({ effects: [liveC.reconfigure(cfg.live ? livePreview(opts) : [])] }); },
    // Find (and Replace): the search panel at the top of the editor; Replace focuses the replace field.
    find(replace = false) {
      view.focus(); openSearchPanel(view);
      const panel = view.dom.querySelector('.cm-search');
      const field = panel && panel.querySelector(replace ? 'input[name=replace]' : 'input[name=search]');
      if (field) { field.focus(); field.select(); }
      return !!panel;
    },
    destroy: () => view.destroy(),
  };
  return api;
}

export { Transaction };
// Markdown -> HTML for small blocks (canvas cards); input is escaped, only simple tags are produced.
export function renderBlocks(text) { return blockHtml(String(text || '').split('\n')); }
export const _test = { buildDecorations, slashCompletion };
