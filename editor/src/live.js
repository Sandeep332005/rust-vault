// Thin CodeMirror 6 shell for the rust-vault Live Preview editor.
// All Markdown/wikilink/callout/table/frontmatter parsing lives in Rust (`src/live_parse.rs`)
// compiled to `assets/rv-live.wasm` and loaded from `/assets/rv-live.wasm`.
import { EditorState, StateField, Compartment, Annotation, Transaction } from '@codemirror/state';
import {
  EditorView, Decoration, WidgetType, keymap, drawSelection, dropCursor,
  placeholder as cmPlaceholder, lineNumbers as cmLineNumbers, highlightSpecialChars,
} from '@codemirror/view';
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands';
import { HighlightStyle, syntaxHighlighting, indentUnit, indentOnInput, foldGutter, foldKeymap, codeFolding } from '@codemirror/language';
import { markdown, markdownLanguage, markdownKeymap } from '@codemirror/lang-markdown';
import { closeBrackets, closeBracketsKeymap, autocompletion, completionKeymap } from '@codemirror/autocomplete';
import { search, searchKeymap, highlightSelectionMatches, openSearchPanel } from '@codemirror/search';
import { tags as t } from '@lezer/highlight';

const External = Annotation.define();
const enc = new TextEncoder(), dec = new TextDecoder();
let wasm = null, wasmPromise = null;
const waiters = new Set();

function callWasm(fn, input) {
  if (!wasm) return null;
  const bytes = enc.encode(input);
  const ptr = wasm.rv_alloc(bytes.length || 1);
  if (bytes.length) new Uint8Array(wasm.memory.buffer, ptr, bytes.length).set(bytes);
  const outPtr = wasm[fn](ptr, bytes.length);
  const outLen = wasm.rv_last_len();
  const out = dec.decode(new Uint8Array(wasm.memory.buffer, outPtr, outLen));
  wasm.rv_free(ptr, bytes.length || 1);
  wasm.rv_free(outPtr, outLen || 1);
  return out;
}
function callJson(fn, payload) {
  const s = callWasm(fn, typeof payload === 'string' ? payload : JSON.stringify(payload));
  return s ? JSON.parse(s) : null;
}
function loadWasm() {
  if (wasm) return Promise.resolve(wasm);
  if (!wasmPromise) {
    wasmPromise = fetch('/assets/rv-live.wasm')
      .then(r => r.arrayBuffer())
      .then(b => WebAssembly.instantiate(b, {}))
      .then(res => { wasm = res.instance.exports; waiters.forEach(fn => fn()); waiters.clear(); return wasm; })
      .catch(() => null);
  }
  return wasmPromise;
}

const esc = s => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
const inlineHtml = s => callWasm('rv_inline_html', s) ?? esc(s);
const blockHtml = lines => callWasm('rv_block_html', lines.join('\n')) ?? lines.map(l => '<p>' + esc(l) + '</p>').join('');
const isMedia = t => /\.(pdf|mp3|wav|m4a|ogg|flac|webm|mp4|mov|mkv|ogv)$/i.test(t);

const bindBlock = (wrap, view, opts) => wrap.addEventListener('mousedown', e => {
  if (e.target.closest('.cm-rv-noedit')) return;
  const link = e.target.closest('[data-target],[data-url]');
  e.preventDefault();
  if (link && opts) {
    if (link.dataset.target && opts.openLink) return opts.openLink(link.dataset.target, e);
    if (link.dataset.url && opts.openUrl) return opts.openUrl(link.dataset.url, e);
  }
  view.dispatch({ selection: { anchor: view.posAtDOM(wrap) } }); view.focus();
});

class SimpleWidget extends WidgetType {
  constructor(cls, text) { super(); this.cls = cls; this.text = text; }
  eq(o) { return o.cls === this.cls && o.text === this.text; }
  toDOM() { const s = document.createElement('span'); s.className = this.cls; if (this.text) s.textContent = this.text; return s; }
}
class LinkWidget extends WidgetType {
  constructor(label, target, resolved, open) { super(); Object.assign(this, { label, target, resolved, open }); }
  eq(o) { return o.label === this.label && o.target === this.target && o.resolved === this.resolved; }
  toDOM() {
    const a = document.createElement('span');
    a.className = 'cm-rv-wikilink' + (this.resolved ? '' : ' cm-rv-unresolved');
    a.textContent = this.label; a.title = this.target;
    a.addEventListener('mousedown', e => { e.preventDefault(); e.stopPropagation(); this.open && this.open(this.target, e); });
    return a;
  }
  ignoreEvent() { return true; }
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
      if (/^\[[ xX]\]$/.test(view.state.doc.sliceString(pos, pos + 3)))
        view.dispatch({ changes: { from: pos + 1, to: pos + 2, insert: this.checked ? ' ' : 'x' } });
    });
    return box;
  }
  ignoreEvent() { return true; }
}
class PropsWidget extends WidgetType {
  constructor(entries) { super(); this.entries = entries; this.key = JSON.stringify(entries); }
  eq(o) { return o.key === this.key; }
  toDOM() {
    const box = document.createElement('div'); box.className = 'cm-rv-props';
    box.innerHTML = '<div class="cm-rv-props-head">Properties</div>' +
      this.entries.map(([k, v]) => `<div class="cm-rv-prop"><span class="cm-rv-prop-k">${esc(k)}</span><span class="cm-rv-prop-v">${esc(v || '—')}</span></div>`).join('');
    return box;
  }
  ignoreEvent() { return false; }
}
class ImageWidget extends WidgetType {
  constructor(src, alt, width, sourcePos) { super(); Object.assign(this, { src, alt, width, sourcePos }); }
  eq(o) { return o.src === this.src && o.alt === this.alt && o.width === this.width; }
  toDOM(view) {
    const wrap = document.createElement('span'); wrap.className = 'cm-rv-img-wrap';
    if (!this.src) { wrap.classList.add('cm-rv-img-missing'); wrap.textContent = 'Image not found: ' + this.alt; return wrap; }
    const img = document.createElement('img'); img.className = 'cm-rv-img'; img.src = this.src; img.alt = this.alt; img.loading = 'lazy';
    if (this.width) img.style.width = this.width + 'px';
    img.addEventListener('error', () => { wrap.classList.add('cm-rv-img-missing'); wrap.textContent = 'Image not found: ' + this.alt; });
    img.addEventListener('load', () => view.requestMeasure());
    wrap.addEventListener('mousedown', e => { e.preventDefault(); view.dispatch({ selection: { anchor: this.sourcePos }, scrollIntoView: false }); view.focus(); });
    wrap.appendChild(img); return wrap;
  }
  get estimatedHeight() { return 200; }
  ignoreEvent() { return true; }
}
class TableWidget extends WidgetType {
  constructor(rows, aligns, srcKey, opts) { super(); Object.assign(this, { rows, aligns, srcKey, opts }); }
  eq(o) { return o.srcKey === this.srcKey; }
  toDOM(view) {
    const wrap = document.createElement('div'); wrap.className = 'cm-rv-table-wrap';
    const table = document.createElement('table'); table.className = 'cm-rv-table';
    this.rows.forEach((row, ri) => {
      const tr = document.createElement('tr'), n = Math.max(this.aligns.length, row.length);
      for (let ci = 0; ci < n; ci++) {
        const cell = row[ci], el = document.createElement(ri === 0 ? 'th' : 'td');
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
        if (link.dataset.target && this.opts.openLink) return this.opts.openLink(link.dataset.target, e);
        if (link.dataset.url && this.opts.openUrl) return this.opts.openUrl(link.dataset.url, e);
      }
      const cell = e.target.closest('[data-pos]'); e.preventDefault();
      view.dispatch({ selection: { anchor: cell ? +cell.dataset.pos : view.posAtDOM(wrap) } }); view.focus();
    });
    return wrap;
  }
  get estimatedHeight() { return 36 * this.rows.length; }
  ignoreEvent() { return true; }
}
class CalloutWidget extends WidgetType {
  constructor(type, fold, title, body, srcKey, opts) { super(); Object.assign(this, { type, fold, title, body, srcKey, opts }); }
  eq(o) { return o.srcKey === this.srcKey; }
  toDOM(view) {
    const meta = callJson('rv_callout_meta', this.type) || { icon: 'edit', color: 'blue' };
    const box = document.createElement('div');
    box.className = 'cm-rv-callout cm-rv-callout-' + meta.color + (this.fold === '-' ? ' is-collapsed' : '');
    box.dataset.callout = this.type;
    const head = document.createElement('div'); head.className = 'cm-rv-callout-title';
    head.innerHTML = `<span class="material-symbols-outlined cm-rv-callout-icon">${meta.icon}</span><span class="cm-rv-callout-text">${this.title ? inlineHtml(this.title) : esc(this.type[0].toUpperCase() + this.type.slice(1))}</span>${this.fold ? '<span class="material-symbols-outlined cm-rv-callout-fold cm-rv-noedit">expand_more</span>' : ''}`;
    const body = document.createElement('div'); body.className = 'cm-rv-callout-body'; body.innerHTML = blockHtml(this.body);
    box.append(head, body);
    if (this.fold) head.querySelector('.cm-rv-callout-fold').addEventListener('mousedown', e => { e.preventDefault(); e.stopPropagation(); box.classList.toggle('is-collapsed'); view.requestMeasure(); });
    bindBlock(box, view, this.opts); return box;
  }
  ignoreEvent() { return true; }
}
class EmbedWidget extends WidgetType {
  constructor(target, section, opts) { super(); Object.assign(this, { target, section, opts }); }
  eq(o) { return o.target === this.target && o.section === this.section; }
  toDOM(view) {
    const box = document.createElement('div'); box.className = 'cm-rv-embed-box';
    const t = this.target;
    if (isMedia(t)) {
      const src = this.opts.resolveAsset ? this.opts.resolveAsset(t, true) : null;
      if (!src) { box.classList.add('cm-rv-img-missing'); box.textContent = 'File not found: ' + t; return box; }
      const isPdf = /\.pdf$/i.test(t), isAudio = /\.(mp3|wav|m4a|ogg|flac|webm)$/i.test(t);
      const el = document.createElement(isPdf ? 'iframe' : isAudio ? 'audio' : 'video');
      el.src = src + (isPdf && this.section ? '#' + this.section : ''); el.className = 'cm-rv-media cm-rv-noedit';
      if (!isPdf) el.controls = true;
      box.appendChild(el); return box;
    }
    const head = document.createElement('div'); head.className = 'cm-rv-embed-head';
    head.innerHTML = `<span class="cm-rv-embed-name">${esc(t + (this.section ? ' › ' + this.section.replace(/^\^/, '') : ''))}</span><span class="material-symbols-outlined cm-rv-embed-open" title="Open">open_in_new</span>`;
    head.querySelector('.cm-rv-embed-open').addEventListener('mousedown', e => { e.preventDefault(); e.stopPropagation(); this.opts.openLink && this.opts.openLink(t + (this.section ? '#' + this.section : ''), e); });
    const body = document.createElement('div'); body.className = 'cm-rv-embed-body'; body.textContent = this.opts.renderEmbed ? 'Loading…' : '';
    box.append(head, body);
    if (this.opts.renderEmbed) Promise.resolve(this.opts.renderEmbed(t, this.section)).then(html => {
      if (html == null) { box.classList.add('cm-rv-embed-missing'); body.textContent = `“${t}” is not created yet. Click to create it.`; body.onmousedown = e => { e.preventDefault(); this.opts.openLink && this.opts.openLink(t, e); }; }
      else body.innerHTML = html || '<p class="cm-rv-embed-empty">Empty note</p>';
      view.requestMeasure();
    }).catch(err => { body.textContent = String(err?.message || err); });
    bindBlock(box, view, this.opts); return box;
  }
  get estimatedHeight() { return 160; }
  ignoreEvent() { return true; }
}
class CodeBlockWidget extends WidgetType {
  constructor(lang, code, opts) { super(); Object.assign(this, { lang, code, opts }); }
  eq(o) { return o.lang === this.lang && o.code === this.code; }
  toDOM(view) {
    const box = document.createElement('div'); box.className = 'cm-rv-codewidget cm-rv-codewidget-' + this.lang;
    try { this.opts.renderCodeBlock(this.lang, this.code, box); } catch (e) { box.textContent = String(e?.message || e); }
    bindBlock(box, view, this.opts); return box;
  }
  get estimatedHeight() { return 240; }
  ignoreEvent() { return true; }
}

const hide = Decoration.replace({});
const bulletW = new SimpleWidget('cm-rv-bullet', '•');
const hrW = new SimpleWidget('cm-rv-hr', '');

function buildDecorations(state, opts) {
  if (!wasm) return Decoration.none;
  const text = state.doc.toString();
  const plan = callJson('rv_plan', {
    doc: text,
    selections: state.selection.ranges.map(r => [r.from, r.to]),
    codeBlockLangs: opts.renderCodeBlock ? (opts.codeBlockLangs || []) : [],
  });
  if (!plan) return Decoration.none;
  const out = [];
  for (const d of plan) {
    switch (d.kind) {
      case 'hide': out.push(hide.range(d.from, d.to)); break;
      case 'mark': out.push(Decoration.mark({ class: d.class, ...(d.url ? { attributes: { 'data-url': d.url } } : {}) }).range(d.from, d.to)); break;
      case 'line': out.push(Decoration.line({ class: d.class }).range(d.from)); break;
      case 'props': out.push(Decoration.replace({ widget: new PropsWidget(d.entries), block: true }).range(d.from, d.to)); break;
      case 'link_widget': out.push(Decoration.replace({ widget: new LinkWidget(d.label, d.target, opts.resolveLink ? opts.resolveLink(d.target.split('#')[0]) : true, opts.openLink) }).range(d.from, d.to)); break;
      case 'bullet': out.push(Decoration.replace({ widget: bulletW }).range(d.from, d.to)); break;
      case 'checkbox': out.push(Decoration.replace({ widget: new CheckboxWidget(d.checked) }).range(d.from, d.to)); break;
      case 'hr': out.push(Decoration.replace({ widget: hrW }).range(d.from, d.to)); break;
      case 'image_widget': {
        const src = opts.resolveAsset ? opts.resolveAsset(d.url, d.is_embed) : d.url;
        const w = new ImageWidget(src, d.alt, d.width, d.from);
        out.push((d.replace ? Decoration.replace({ widget: w }) : Decoration.widget({ widget: w, side: 1 })).range(d.from, d.to));
        break;
      }
      case 'embed_widget': {
        const w = new EmbedWidget(d.target, d.section, opts);
        out.push((d.replace ? Decoration.replace({ widget: w, block: true }) : Decoration.widget({ widget: w, block: true, side: 1 })).range(d.from, d.to));
        break;
      }
      case 'table_widget': out.push(Decoration.replace({ widget: new TableWidget(d.rows, d.aligns, text.slice(d.from, d.to), opts), block: true }).range(d.from, d.to)); break;
      case 'callout_widget': out.push(Decoration.replace({ widget: new CalloutWidget(d.callout_type, d.fold, d.title, d.body, text.slice(d.from, d.to), opts), block: true }).range(d.from, d.to)); break;
      case 'code_block_widget': out.push(Decoration.replace({ widget: new CodeBlockWidget(d.lang, d.code, opts), block: true }).range(d.from, d.to)); break;
    }
  }
  return Decoration.set(out, true);
}

const livePreview = opts => StateField.define({
  create: st => buildDecorations(st, opts),
  update: (decos, tr) => (tr.docChanged || tr.selection || tr.effects.length) ? buildDecorations(tr.state, opts) : decos,
  provide: f => EditorView.decorations.from(f),
});

const highlight = HighlightStyle.define([
  { tag: t.heading, fontWeight: '700' }, { tag: t.emphasis, fontStyle: 'italic' },
  { tag: t.strong, fontWeight: '700' }, { tag: t.strikethrough, textDecoration: 'line-through' },
  { tag: t.link, color: 'var(--rv-link)' }, { tag: t.url, color: 'var(--rv-faint)' },
  { tag: t.monospace, fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace', fontSize: '0.9em' },
  { tag: t.processingInstruction, color: 'var(--rv-faint)' }, { tag: t.quote, color: 'var(--rv-muted)' },
  { tag: t.meta, color: 'var(--rv-faint)' },
]);

const wikiCompletion = opts => ctx => {
  const before = ctx.matchBefore(/\[\[[^\]\n]*/);
  if (!before || !opts.listNotes) return null;
  return {
    from: before.from + 2,
    options: opts.listNotes().map(n => ({ label: n.label, detail: n.detail || '', apply: (view, _c, from, to) => {
      const close = view.state.sliceDoc(to, to + 2) === ']]' ? '' : ']]';
      view.dispatch({ changes: { from, to, insert: n.label + close }, selection: { anchor: from + n.label.length + 2 } });
    } })),
    validFor: /^[^\]\n]*$/,
  };
};

const slashCompletion = opts => ctx => {
  if (!opts.slashCommands || !wasm) return null;
  const hit = callJson('rv_slash_trigger', { doc: ctx.state.doc.toString(), pos: ctx.pos });
  if (!hit) return null;
  const cmds = opts.slashCommands();
  if (!cmds?.length) return null;
  return {
    from: hit.from,
    options: cmds.map(c => ({ label: c.label, detail: c.hotkey || '', type: 'rv-slash', apply: (view, _c, from, to) => {
      view.dispatch({ changes: { from: from - 1, to, insert: '' }, selection: { anchor: from - 1 } });
      setTimeout(() => c.run(), 0);
    } })),
    validFor: /^[^\/\n]*$/,
  };
};

export function create(parent, opts = {}) {
  const liveC = new Compartment(), lnC = new Compartment(), brC = new Compartment(), attrC = new Compartment(), tabC = new Compartment(), clsC = new Compartment();
  let cfg = Object.assign({ live: true, lineNumbers: false, closeBrackets: true, spellcheck: false, rtl: false, tabSize: 4, indentTabs: true, wrapMarkdown: true }, opts);
  const editorClass = () => EditorView.editorAttributes.of({ class: 'cm-rv' + (cfg.live ? ' cm-rv-live' : '') });
  const wrapInput = EditorView.inputHandler.of((view, from, to, text) => {
    if (!cfg.wrapMarkdown || from === to || !['*', '_', '~', '=', '`'].includes(text)) return false;
    view.dispatch({ changes: { from, to, insert: text + view.state.sliceDoc(from, to) + text }, selection: { anchor: from + 1, head: to + 1 } });
    return true;
  });
  const events = EditorView.domEventHandlers({
    mousedown(e) {
      const a = e.target.closest?.('.cm-rv-link[data-url]');
      if (!a || e.button !== 0) return false;
      e.preventDefault(); opts.openUrl?.(a.dataset.url, e); return true;
    },
    paste(e, view) {
      const html = e.clipboardData?.getData('text/html');
      if (!html || !opts.pasteHtml) return false;
      const md = opts.pasteHtml(html); if (md == null) return false;
      e.preventDefault(); view.dispatch(view.state.replaceSelection(md)); return true;
    },
    wheel(e) {
      if (!(e.ctrlKey || e.metaKey) || !opts.wheelZoom) return false;
      if (opts.wheelZoom(e.deltaY < 0 ? 1 : -1) === false) return false;
      e.preventDefault(); return true;
    },
    focus() { opts.onFocus?.(); return false; },
    blur() { opts.onBlur?.(); return false; },
  });
  const listener = EditorView.updateListener.of(u => {
    const ext = u.transactions.some(tr => tr.annotation(External));
    if (u.docChanged && !ext) opts.onChange?.(u.state.doc.toString());
    if (u.selectionSet || u.docChanged) { const r = u.state.selection.main; opts.onSelection?.(r.from, r.to); }
  });
  const extensions = () => [
    history(), drawSelection(), dropCursor(), highlightSpecialChars(), indentOnInput(), EditorView.lineWrapping,
    markdown({ base: markdownLanguage, addKeymap: true }), syntaxHighlighting(highlight), highlightSelectionMatches(), search({ top: true }),
    autocompletion({ override: [wikiCompletion(opts), slashCompletion(opts)], icons: false }),
    codeFolding({ placeholderDOM: () => Object.assign(document.createElement('span'), { className: 'cm-rv-folded', textContent: '…' }) }),
    foldGutter({ markerDOM: open => Object.assign(document.createElement('span'), { className: 'material-symbols-outlined cm-rv-fold' + (open ? '' : ' is-closed'), textContent: open ? 'expand_more' : 'chevron_right' }) }),
    keymap.of([...foldKeymap, ...closeBracketsKeymap, ...completionKeymap, ...searchKeymap, ...markdownKeymap, ...historyKeymap, ...defaultKeymap, indentWithTab]),
    liveC.of(cfg.live ? livePreview(opts) : []), clsC.of(editorClass()), lnC.of(cfg.lineNumbers ? cmLineNumbers() : []),
    brC.of(cfg.closeBrackets ? closeBrackets() : []),
    attrC.of(EditorView.contentAttributes.of({ spellcheck: cfg.spellcheck ? 'true' : 'false', dir: cfg.rtl ? 'rtl' : 'auto', autocorrect: 'off', autocapitalize: 'off' })),
    tabC.of([EditorState.tabSize.of(cfg.tabSize), indentUnit.of(cfg.indentTabs ? '\t' : ' '.repeat(cfg.tabSize))]),
    cmPlaceholder(opts.placeholder || ''), wrapInput, events, listener, EditorView.theme({}, { dark: false }),
  ];
  const fmStart = doc => { const fm = callJson('rv_frontmatter', doc); return fm ? Math.min(doc.length, fm.to + 1) : 0; };
  const initDoc = opts.doc || '';
  const view = new EditorView({ parent, state: EditorState.create({ doc: initDoc, selection: { anchor: fmStart(initDoc) }, extensions: extensions() }) });
  const refresh = () => view.dispatch({ effects: [liveC.reconfigure(cfg.live ? livePreview(opts) : [])] });
  if (!wasm) { waiters.add(refresh); loadWasm(); }
  return {
    view,
    getDoc: () => view.state.doc.toString(),
    setDoc(text) {
      if (text === view.state.doc.toString()) return;
      const at = fmStart(text);
      view.setState(EditorState.create({ doc: text, selection: { anchor: at }, extensions: extensions() }));
      opts.onSelection?.(at, at);
    },
    replace(from, to, text, selFrom, selTo) {
      const len = view.state.doc.length;
      from = Math.max(0, Math.min(from, len)); to = Math.max(from, Math.min(to, len));
      const spec = { changes: { from, to, insert: text }, userEvent: 'input', scrollIntoView: true };
      if (selFrom !== undefined) {
        const nl = len - (to - from) + text.length;
        spec.selection = { anchor: Math.min(selFrom, nl), head: Math.min(selTo ?? selFrom, nl) };
      }
      view.dispatch(spec);
    },
    setSelection(a, b, scroll = true) {
      const len = view.state.doc.length;
      view.dispatch({ selection: { anchor: Math.min(a, len), head: Math.min(b ?? a, len) }, scrollIntoView: scroll, annotations: External.of(true) });
    },
    getSelection: () => { const r = view.state.selection.main; return [r.from, r.to]; },
    focus: () => view.focus(),
    hasFocus: () => view.hasFocus,
    configure(next) {
      cfg = Object.assign(cfg, next);
      view.dispatch({ effects: [
        liveC.reconfigure(cfg.live ? livePreview(opts) : []), clsC.reconfigure(editorClass()),
        lnC.reconfigure(cfg.lineNumbers ? cmLineNumbers() : []), brC.reconfigure(cfg.closeBrackets ? closeBrackets() : []),
        attrC.reconfigure(EditorView.contentAttributes.of({ spellcheck: cfg.spellcheck ? 'true' : 'false', dir: cfg.rtl ? 'rtl' : 'auto', autocorrect: 'off', autocapitalize: 'off' })),
        tabC.reconfigure([EditorState.tabSize.of(cfg.tabSize), indentUnit.of(cfg.indentTabs ? '\t' : ' '.repeat(cfg.tabSize))]),
      ] });
    },
    refresh,
    find(replace = false) {
      view.focus(); openSearchPanel(view);
      const panel = view.dom.querySelector('.cm-search');
      const field = panel?.querySelector(replace ? 'input[name=replace]' : 'input[name=search]');
      if (field) { field.focus(); field.select(); }
      return !!panel;
    },
    destroy: () => { waiters.delete(refresh); view.destroy(); },
  };
}

export { Transaction };
export function renderBlocks(text) { return blockHtml(String(text || '').split('\n')); }
export const _test = { buildDecorations, slashCompletion, loadWasm };
