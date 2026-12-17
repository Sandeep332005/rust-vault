const { JSDOM, VirtualConsole } = require(process.env.JSDOM_PATH || 'jsdom');
const fs = require('fs');
const html = fs.readFileSync(process.argv[2], 'utf8');
const errors = [];
const vc = new VirtualConsole();
vc.on('jsdomError', e => errors.push('jsdomError: ' + (e.detail && e.detail.stack || e.stack || e.message).split('\n').slice(0, 3).join(' | ')));
vc.on('error', (...a) => errors.push('console.error: ' + a.map(x => x && x.stack ? x.stack.split('\n').slice(0, 2).join(' | ') : String(x)).join(' ')));
const store = process.argv[3] ? JSON.parse(fs.readFileSync(process.argv[3], 'utf8')) : {};
const dom = new JSDOM(html, {
  url: 'http://localhost:3077/', runScripts: 'dangerously', virtualConsole: vc, pretendToBeVisual: true,
  beforeParse(w) {
    Object.entries(store).forEach(([k, v]) => w.localStorage.setItem(k, typeof v === 'string' ? v : JSON.stringify(v)));
    w.fetch = (u, o) => fetch(new URL(u, 'http://localhost:3077/').href, o);
    w.matchMedia = w.matchMedia || (() => ({ matches: false, addEventListener() {}, addListener() {}, removeEventListener() {} }));
    w.ResizeObserver = class { observe() {} unobserve() {} disconnect() {} };
    w.HTMLCanvasElement.prototype.getContext = function () { return new Proxy({}, { get: (t, k) => k in t ? t[k] : (k === 'measureText' ? () => ({ width: 10 }) : () => {}), set: (t, k, v) => (t[k] = v, true) }); };
    w.addEventListener('error', e => errors.push('window.error: ' + e.message + ' @' + e.lineno));
  },
});
const w = dom.window;
w.Range.prototype.getClientRects = function () { return []; };
w.Range.prototype.getBoundingClientRect = function () { return { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 }; };
w.Element.prototype.getClientRects = w.Element.prototype.getClientRects || function () { return []; };
setTimeout(async () => {
  const d = dom.window.document;
  const before = errors.length;
  // Open a note from the explorer, type a shortcut, open a new tab.
  const f = [...d.querySelectorAll('#sidebar .sidebar-file')].find(b => /Learning Rust/.test(b.textContent)) || d.querySelector('#sidebar .sidebar-file');
  if (f) f.click();
  await new Promise(r => setTimeout(r, 1500));
  const cm = d.querySelector('#rv-cm-mount .cm-content');
  console.log('opened:', f && f.dataset.file, '| editor text starts:', cm ? JSON.stringify(cm.textContent.slice(0, 40)) : 'NO EDITOR',
    '| heading lines:', d.querySelectorAll('#rv-cm-mount .cm-rv-h').length, '| props widget:', !!d.querySelector('#rv-cm-mount .cm-rv-props'),
    '| editor classes:', (d.querySelector('#rv-cm-mount .cm-editor')||{}).className, '| inline title:', d.querySelector('#rv-cm-title') && d.querySelector('#rv-cm-title').textContent);
  d.dispatchEvent(new w.KeyboardEvent('keydown', { key: 'b', metaKey: true, bubbles: true }));
  const plus = d.getElementById('btn-new-tab'); if (plus) plus.click();
  await new Promise(r => setTimeout(r, 300));
  console.log('new tab page visible:', !d.getElementById('new-tab-page').hidden, '| buttons:', d.querySelectorAll('#new-tab-page .rv-nt-btn').length,
    '| canvas visible:', !d.getElementById('canvas-view').hidden);
  // Canvas: New canvas from the new-tab page, add a card, wait for autosave.
  const nc = [...d.querySelectorAll('#new-tab-page .rv-nt-btn')].find(b => /New canvas/.test(b.textContent)); if (nc) nc.click();
  await new Promise(r => setTimeout(r, 1200));
  const cv = d.getElementById('canvas-view');
  console.log('canvas tab visible:', cv && !cv.hidden, '| board:', !!d.querySelector('.rvc'), '| toolbar buttons:', d.querySelectorAll('.rvc-toolbar button').length,
    '| active tab title:', (d.querySelector('#tab-list>div.bg-light-surface-container-lowest .truncate') || {}).textContent);
  const add = d.querySelector('.rvc-toolbar button'); if (add) add.click();
  await new Promise(r => setTimeout(r, 900));
  console.log('cards on board:', d.querySelectorAll('.rvc-node').length, '| explorer shows canvas:', !!d.querySelector('#sidebar .sidebar-file[data-file$=".canvas"] .rv-file-badge'));
  console.log('errors after interaction:', errors.slice(before).filter(x => !/getClientRects|getBoundingClientRect/.test(x)).join('\n  ') || 'none');
  const q = s => d.querySelector(s);
  console.log('errors:', errors.length ? '\n  ' + errors.join('\n  ') : 'none');
  console.log('explorer files:', d.querySelectorAll('#sidebar .sidebar-file').length, '| tabs:', d.querySelectorAll('#tab-list>div').length,
    '| live editor:', !!q('.cm-rv'), '| pane B open:', q('#rv-pane-b') ? !q('#rv-pane-b').hidden : 'missing', '| right sidebar:', q('#rv-right') ? !q('#rv-right').hidden : 'missing',
    '| banner:', q('#rv-err-banner') ? q('#rv-err-banner').textContent : 'none');
  process.exit(0);
}, 4000);
