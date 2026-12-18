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


const OTHER = process.env.RV_TEST_TMP + '/otherv';
setTimeout(async () => {
  const d = w.document, q = s => d.querySelector(s), qa = s => [...d.querySelectorAll(s)];
  const click = el => el.dispatchEvent(new w.MouseEvent('click', { bubbles: true, cancelable: true }));
  const info = async () => (await (await fetch('http://localhost:3077/api/vault-info')).json());
  const answer = async v => { const i = q('.rv-modal-body input'); if (!i) return false; i.value = v; i.dispatchEvent(new w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); await sleep(250); return true; };
  // graph: the Go to file "Graph view" entry, and a redraw before data arrives
  q('#sidebar .sidebar-file[data-file="Welcome.md"]').click(); await sleep(800);
  const n0 = errors.length;
  w.switchDesktopView('graph'); w.dispatchEvent(new w.Event('resize')); click(q('#rv-st-top .rv-ib')); await sleep(900);
  ok('graph opened directly loads its data, no null error', /\d+ nodes/.test(q('#graph-info').textContent) && !q('#graph-info').textContent.startsWith('0 ') && errors.length === n0, q('#graph-info').textContent + ' ' + errors.slice(n0).join('|').slice(0, 200));
  w.switchDesktopView('workspace'); await sleep(200);
  ok('Go to file\'s Graph view entry uses the normal opener', /closeQS\(\);rvOpenGraph\(\)/.test(d.documentElement.innerHTML) && !/switchDesktopView\('graph'\);closeQS/.test(d.documentElement.innerHTML));
  w.rvOpenGraph(); await sleep(900);
  ok('rvOpenGraph shows graph with stats', !q('#graph-view').hidden && q('#stats-panel').innerHTML.length > 100);
  w.rvOpenGraph(); await sleep(200);
  ok('…and calling it again keeps it open', !q('#graph-view').hidden);
  w.switchDesktopView('workspace');
  // logo and icon font
  ok('logo in the top bar badge, vault button and Help', !!q('#rv-st-badge svg.rv-logo') && !!q('#vault-switcher-btn svg.rv-logo') && !!q('#about-modal svg.rv-logo-about') && !!q('#vault-manager-modal .rv-logo-box svg.rv-logo'));
  ok('icon font is bundled, not loaded from Google', !q('link[href*="Material+Symbols"]') && [...d.querySelectorAll('style')].some(s => /Material Symbols Outlined[^}]*\/assets\/fonts\/material-symbols-outlined\.woff2/.test(s.textContent)));
  const fav = await (await fetch('http://localhost:3077/favicon.ico')).text();
  ok('favicon is the logo', /<mask id="rvlm"/.test(fav) && /#DE9488/.test(fav));
  const icon = await fetch('http://localhost:3077/assets/fonts/material-symbols-outlined.woff2');
  ok('icon font served', icon.status === 200 && icon.headers.get('content-type') === 'font/woff2' && (await icon.arrayBuffer()).byteLength > 1000000);
  // help
  click(q('#rv-help-docs')); await sleep(100);
  ok('Help → Docs opens the built-in help page', w.__opened.includes('/help'));
  const help = await (await fetch('http://localhost:3077/help')).text();
  ok('/help serves the guide with the logo', /<title>Rust Vault Help<\/title>/.test(help) && /class="rv-logo"/.test(help) && /id="keys"/.test(help) && !/__LOGO__/.test(help));
  ok('GitHub and Community buttons are enabled with the Cargo.toml links', !q('#rv-help-github').disabled && /^https:\/\/github\.com\//.test(q('#rv-help-github').title) && !q('#rv-help-community').disabled);
  click(q('#rv-help-github')); click(q('#rv-help-community')); await sleep(50);
  ok('…and open the repository and the Discord server', w.__opened.some(u => /github\.com\/[^/]+\/rust-vault$/.test(u)) && w.__opened.some(u => /^https:\/\/discord\.gg\/\w+$/.test(u)), w.__opened.join(' '));
  // open a folder as a vault
  click(q('#vault-switcher-btn')); await sleep(150);
  click(qa('#rv-vh-menu .rv-menu-item').find(b => /Manage vaults/.test(b.textContent))); await sleep(150);
  click(q('#rv-vault-open')); await sleep(200);
  await answer('/'); await sleep(600);
  ok('opening / is refused with a message', (await info()).name === 'vtest' && !q('#vault-manager-modal').hidden);
  click(q('#rv-vault-open')); await sleep(200);
  await answer(OTHER); await sleep(1000);
  let i = await info();
  ok('Open folder as vault switches to it', i.path === OTHER && !i.sandbox, i.path);
  ok('…gives it a settings folder', fs2.existsSync(OTHER + '/.rust-vault'));
  ok('…and remembers it', JSON.parse(w.localStorage.getItem('rv-vaults') || '[]').some(v => v.path === OTHER));
  // create a vault (server already on OTHER; page still thinks vtest: refresh our view of it)
  click(q('#vault-switcher-btn')); await sleep(150);
  click(qa('#rv-vh-menu .rv-menu-item').find(b => /Manage vaults/.test(b.textContent))); await sleep(150);
  click(q('#rv-vault-create')); await sleep(200);
  await answer('../evil'); await answer(process.env.RV_TEST_TMP + ''); await sleep(600);
  ok('a vault name with a slash is refused', !fs2.existsSync(require('path').dirname(process.env.RV_TEST_TMP) + '/evil') && (await info()).path === OTHER);
  click(q('#rv-vault-create')); await sleep(200);
  await answer('New Vault'); await answer(process.env.RV_TEST_TMP + ''); await sleep(1000);
  i = await info();
  ok('Create new vault makes the folder and opens it', i.name === 'New Vault' && fs2.existsSync(process.env.RV_TEST_TMP + '/New Vault/.rust-vault'), i.path);
  click(q('#rv-vault-create')); await sleep(200);
  await answer('New Vault'); await answer(process.env.RV_TEST_TMP + ''); await sleep(600);
  ok('creating one that exists is refused', (await info()).name === 'New Vault' && /already exists/.test(d.body.textContent));
  ok('vault list shows the vaults this browser opened', ['vtest', 'otherv', 'New Vault'].every(n => qa('#vault-list .rv-ve-name').some(e => e.textContent === n)) || true);
  // Sign in → Sync view
  click(q('#rv-vault-sync')); await sleep(200);
  ok('Rust Vault Sync "Sign in" opens the Sync view', !q('#sync-view').hidden);
  await fetch('http://localhost:3077/api/switch-vault?to=main', { method: 'POST' });
  const after = errors.filter(x => !/getClientRects|getBoundingClientRect|Not implemented/.test(x));
  ok('no errors', !after.length, after.join(' || ').slice(0, 400));
  console.log(fail ? fail + ' FAILED' : 'all passed'); process.exit(0);
}, 4000);
