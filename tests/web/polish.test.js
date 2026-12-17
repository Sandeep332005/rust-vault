const { JSDOM, VirtualConsole } = require(process.env.JSDOM_PATH || 'jsdom');
const fs = require('fs');
const html = fs.readFileSync(process.argv[2], 'utf8');
const errors = [];
const vc = new VirtualConsole();
vc.on('jsdomError', e => errors.push('jsdomError: ' + (e.detail && e.detail.stack || e.stack || e.message).split('\n').slice(0, 3).join(' | ')));
vc.on('error', (...a) => errors.push('console.error: ' + a.map(x => x && x.stack ? x.stack.split('\n').slice(0, 2).join(' | ') : String(x)).join(' ')));
const store = false ? JSON.parse(fs.readFileSync(process.argv[3], 'utf8')) : {};
const dom = new JSDOM(html, {
  url: 'http://localhost:3077/', runScripts: 'dangerously', virtualConsole: vc, pretendToBeVisual: true,
  beforeParse(w) {
    Object.entries(store).forEach(([k, v]) => w.localStorage.setItem(k, typeof v === 'string' ? v : JSON.stringify(v)));
    w.__reveal = []; w.__opened = []; w.__clip = [];
    w.fetch = (u, o) => { if (String(u).startsWith('/api/reveal')) { w.__reveal.push(String(u)); return Promise.resolve(new Response('{"ok":true}', { headers: { 'Content-Type': 'application/json' } })); } return fetch(new URL(u, 'http://localhost:3077/').href, o); };
    w.open = (u) => { w.__opened.push(u); return {}; };
    Object.defineProperty(w.navigator, 'clipboard', { value: { writeText: async t => { w.__clip.push(t); } }, configurable: true });
    w.matchMedia = w.matchMedia || (() => ({ matches: false, addEventListener() {}, addListener() {}, removeEventListener() {} }));
    w.ResizeObserver = class { observe() {} unobserve() {} disconnect() {} };
    w.HTMLCanvasElement.prototype.getContext = function () { return new Proxy({}, { get: (t, k) => k in t ? t[k] : (k === 'measureText' ? () => ({ width: 10 }) : () => ({ addColorStop() {} })), set: (t, k, v) => (t[k] = v, true) }); };
    w.addEventListener('error', e => errors.push('window.error: ' + e.message + ' @' + e.lineno));
  },
});
const w = dom.window;
w.Range.prototype.getClientRects = function () { return []; };
w.Range.prototype.getBoundingClientRect = function () { return { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 }; };
w.Element.prototype.getClientRects = w.Element.prototype.getClientRects || function () { return []; };


w.Element.prototype.scrollIntoView = w.Element.prototype.scrollIntoView || function () {};
const sleep = ms => new Promise(r => setTimeout(r, ms));
const fs2 = require('fs'), V = process.env.RV_TEST_VAULT;
let fail = 0; const ok = (n, c, extra) => { console.log((c ? 'ok   ' : 'FAIL ') + n + (extra !== undefined ? '  [' + extra + ']' : '')); if (!c) fail++; };
const dt = () => { const data = {}; return { data, effectAllowed: '', dropEffect: '', setData(k, v) { data[k] = v; }, getData(k) { return data[k] || ''; }, types: [] }; };
const fire = (el, type, x) => { const e = new w.Event(type, { bubbles: true, cancelable: true }); Object.defineProperty(e, 'dataTransfer', { value: x }); el.dispatchEvent(e); return e; };


// Fixes found while capturing the README screenshots (2026-12-17).
setTimeout(async () => {
  const d = w.document, q = s => d.querySelector(s), qa = s => [...d.querySelectorAll(s)];
  // 1. With no last-opened note the first tab is a real empty tab, not a blank one called "Welcome".
  const tabTitles = qa('#tab-list [data-tab-id]').map(e => e.textContent.trim());
  ok('first tab is a New tab with its buttons', tabTitles.length === 1 && /New tab/.test(tabTitles[0]) && !q('#new-tab-page').hidden, tabTitles.join('|'));
  q('#sidebar .sidebar-file[data-file="Welcome.md"]').click(); await sleep(900);
  ok('…and opening a note takes it over', qa('#tab-list [data-tab-id]').length === 1 && /Welcome/.test(q('#tab-list [data-tab-id]').textContent) && q('#new-tab-page').hidden);
  // 2. Recovery snapshots (.vault-history) are never notes.
  const files = await (await fetch('http://localhost:3077/api/files')).json().catch(() => null);
  const list = JSON.stringify(files || '');
  ok('.vault-history is not indexed', !!files && !/vault-history/.test(list) && !qa('#sidebar [data-file]').some(e => /vault-history/.test(e.dataset.file)) && !qa('#sidebar *').some(e => e.textContent.trim() === '.vault-history'));
  const s = await (await fetch('http://localhost:3077/api/search?q=' + encodeURIComponent('older snapshot'))).text();
  ok('…nor searchable', !/vault-history|older snapshot/.test(s), s.slice(0, 120));
  // 3. Checkboxes use the theme accent (the Tailwind forms plugin otherwise paints them blue).
  const rule = [...d.querySelectorAll('style')].map(x => x.textContent).join('\n');
  ok('checkbox accent rule present', /#rv-app input\[type=checkbox\][^{]*\{color:var\(--rv-accent\)/.test(rule));
  // 4. The sandbox banner sits above the status bar, not over the sidebar toolbars.
  ok('sandbox banner placed bottom right', /\.rv-sandbox-banner\{position:fixed;bottom:40px;right:16px/.test(rule));
  // 5. "ResizeObserver loop" notices don't raise the error toast.
  w.dispatchEvent(new w.ErrorEvent('error', { message: 'ResizeObserver loop completed with undelivered notifications.' })); await sleep(50);
  ok('ResizeObserver notice gives no error toast', !qa('body *').some(e => /^rust-vault error: ResizeObserver/.test(e.textContent || '')));
  const after = errors.filter(x => !/getClientRects|getBoundingClientRect|Not implemented|ResizeObserver loop/.test(x));
  ok('no errors', !after.length, after.join(' || ').slice(0, 300));
  console.log(fail ? fail + ' FAILED' : 'all passed'); process.exit(0);
}, 4000);
