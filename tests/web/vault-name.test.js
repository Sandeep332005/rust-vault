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


setTimeout(async () => {
  const d = w.document, q = s => d.querySelector(s), qa = s => [...d.querySelectorAll(s)];
  const click = el => el.dispatchEvent(new w.MouseEvent('click', { bubbles: true, cancelable: true }));
  const info = async () => (await (await fetch('http://localhost:3077/api/vault-info')).json());
  const answer = async v => { const i = q('.rv-modal-body input'); if (!i) return false; i.value = v; i.dispatchEvent(new w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); await sleep(300); return true; };
  ok('default name is the folder name', (await info()).name === 'vtest');
  click(q('#vault-switcher-btn')); await sleep(150);
  click(qa('#rv-vh-menu .rv-menu-item').find(b => /Rename vault/.test(b.textContent))); await sleep(200);
  await answer('Rust Vault');
  const i = await info();
  ok('Rename vault sets the shown name', i.name === 'Rust Vault' && i.mainName === 'Rust Vault');
  ok('…updates the badge and sidebar now', q('#rv-st-vault').textContent === 'Rust Vault' && q('#vault-name-label').textContent === 'Rust Vault');
  ok('…keeps the folder name on disk', fs2.existsSync(V) && JSON.parse(fs2.readFileSync(V + '.rust-vault/vault.json', 'utf8')).name === 'Rust Vault');
  const bad = await fetch('http://localhost:3077/api/vault-name?name=' + encodeURIComponent('a\nb'), { method: 'POST' });
  ok('a name with a line break is refused', bad.status === 400 && (await info()).name === 'Rust Vault');
  const xo = await fetch('http://localhost:3077/api/vault-name?name=x', { method: 'POST', headers: { Origin: 'http://evil.example' } });
  ok('cross-origin rename refused', xo.status >= 400 && (await info()).name === 'Rust Vault');
  await fetch('http://localhost:3077/api/vault-name?name=', { method: 'POST' });
  ok('empty name goes back to the folder name', (await info()).name === 'vtest' && !fs2.existsSync(V + '.rust-vault/vault.json'));
  await fetch('http://localhost:3077/api/switch-vault?to=sandbox', { method: 'POST' });
  ok('the sandbox cannot be renamed', (await fetch('http://localhost:3077/api/vault-name?name=x', { method: 'POST' })).status === 400);
  await fetch('http://localhost:3077/api/switch-vault?to=main', { method: 'POST' });
  const after = errors.filter(x => !/getClientRects|getBoundingClientRect|Not implemented/.test(x));
  ok('no errors', !after.length, after.join(' || ').slice(0, 300));
  console.log(fail ? fail + ' FAILED' : 'all passed'); process.exit(0);
}, 4000);
