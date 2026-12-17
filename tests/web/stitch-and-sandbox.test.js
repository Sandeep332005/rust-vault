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

const PHASE = process.argv[3] || 'main';
setTimeout(async () => {
  const d = w.document, q = s => d.querySelector(s), qa = s => [...d.querySelectorAll(s)], root = d.documentElement;
  const click = el => el.dispatchEvent(new w.MouseEvent('click', { bubbles: true, cancelable: true }));
  const menuItems = () => qa('#rv-vh-menu .rv-menu-item').map(b => b.textContent);
  const info = async () => (await (await fetch('http://localhost:3077/api/vault-info')).json());
  if (PHASE === 'sandbox') {
    ok('sandbox page: banner shown', !!q('#rv-sandbox-banner') && /sandbox vault/.test(q('#rv-sandbox-banner').textContent));
    ok('sandbox page: badge says sandbox', q('#rv-st-vault').textContent === 'Rust Vault Sandbox');
    ok('sandbox page: explorer shows the starter notes', qa('#sidebar .sidebar-file').map(e => e.dataset.file).sort().join(',') === 'Daily note.md,Guides/Formatting.md,Guides/Links and graph.md,Start here.md', qa('#sidebar .sidebar-file').map(e => e.dataset.file).join(','));
    ok('sandbox page: status says Sandbox vault', q('#rv-st-ready-text').textContent === 'Sandbox vault');
    ok('sandbox page: Help card offers Exit', q('#rv-help-sandbox') && q('#rv-help-sandbox').textContent === 'Exit');
    const mp = (await info()).mainPath;
    w.localStorage.setItem('rv-state:' + mp, JSON.stringify({ 'rv-last-file': 'Welcome.md' }));
    w.localStorage.setItem('rv-sandbox-from', mp);
    click(q('#rv-sandbox-banner .rv-sb-exit')); await sleep(1500);
    const i = await info();
    ok('Exit sandbox returns the server to your vault', !i.sandbox && i.name === 'vtest');
    ok('…and restores that vault\'s page state', w.localStorage.getItem('rv-last-file') === 'Welcome.md' && w.localStorage.getItem('rv-state-owner') === mp);
  } else {
    ok('Stitch style is on by default', root.classList.contains('rv-st'));
    ok('bundled fonts injected', /@font-face\{font-family:"Space Grotesk"[^}]*\/assets\/fonts\/space-grotesk\.woff2/.test((q('#rv-font-faces') || {}).textContent || ''));
    ok('no Google font request by default', !q('link[href*="family=Newsreader"]') && !q('#rv-font-google'));
    ok('top bar built', !!q('#rv-st-top') && /Go to file/.test(q('#rv-st-top').textContent));
    ok('vault badge shows the vault name', q('#rv-st-vault').textContent === 'vtest', q('#rv-st-vault').textContent);
    ok('left tabs labelled Files / Search / Saved', qa('.rv-left [data-left-tab] .rv-tab-label').map(x => x.textContent).join('/') === 'Files/Search/Saved');
    ok('inspector title shows the active panel', q('#rv-right-title') && q('#rv-right-title').textContent === 'Backlinks', q('#rv-right-title') && q('#rv-right-title').textContent);
    ok('status bar: Local vault ready', q('#rv-st-ready-text').textContent === 'Local vault ready');
    ok('sync button warns when sync is not set up', q('#rv-sync-btn').classList.contains('warn') && q('#rv-sync-btn').title === 'Sync: not set up', q('#rv-sync-btn').title);
    click(q('#rv-sync-btn')); await sleep(300);
    ok('sync popover', /Sync: not set up/.test(menuItems().join('|')) && menuItems().some(t => /Open GitHub sync/.test(t)) && menuItems().some(t => /Settings/.test(t)), menuItems().join(' | '));
    d.body.dispatchEvent(new w.MouseEvent('mousedown', { bubbles: true }));
    // theme toggle
    const wasDark = root.classList.contains('dark');
    click(q('#rv-st-theme')); await sleep(100);
    ok('theme toggle switches scheme and label', root.classList.contains('dark') !== wasDark && q('#rv-st-theme').textContent.includes(wasDark ? 'Dark' : 'Light'), q('#rv-st-theme').textContent);
    click(q('#rv-st-theme')); await sleep(100);
    // right panel title follows the panel
    const ob = q('#rv-right-tabs [data-right-panel="outline"]'); if (ob) { click(ob); await sleep(200); }
    ok('inspector title follows (Outline)', q('#rv-right-title').textContent === 'Outline', q('#rv-right-title').textContent);
    // stacked tabs
    const open = async f => { q('#btn-new-tab').click(); await sleep(200); q('#sidebar .sidebar-file[data-file="' + f + '"]').click(); await sleep(1000); };
    q('#sidebar .sidebar-file[data-file="Welcome.md"]').click(); await sleep(1000);
    await open('Ideas.md'); await open('Workflow.md');
    const tabBtn = qa('#tab-bar .rv-ib').find(b => b.title === 'Show open tabs');
    click(tabBtn); await sleep(100);
    const stackItem = qa('#rv-tab-menu .rv-menu-item').find(b => /Stack tabs/.test(b.textContent));
    ok('tab list menu offers Stack tabs', !!stackItem);
    click(stackItem); await sleep(200);
    ok('stacking shows a spine for each inactive tab', qa('#rv-spines .rv-spine').length === 2 && q('#rv-pane-a').classList.contains('rv-stacked'), qa('#rv-spines .rv-spine').map(s => s.title).join(','));
    const sp = qa('#rv-spines .rv-spine').find(s => /Welcome/.test(s.title));
    click(sp); await sleep(800);
    ok('clicking a spine opens that tab, with the slide', /Welcome/.test(q('#tab-list > div.bg-light-surface-container-lowest').textContent) && q('#rv-pane-a').classList.contains('rv-sliding'));
    ok('spines now show the other two', qa('#rv-spines .rv-spine').map(s => s.title).sort().join(',') === 'Ideas,Workflow', qa('#rv-spines .rv-spine').map(s => s.title).join(','));
    click(qa('#rv-spines .rv-spine')[0].querySelector('.rv-spine-x')); await sleep(500);
    ok('the spine × closes that tab', q('#tab-list').children.length === 2 && qa('#rv-spines .rv-spine').length === 1);
    click(tabBtn); await sleep(100); click(qa('#rv-tab-menu .rv-menu-item').find(b => /Stack tabs/.test(b.textContent))); await sleep(200);
    ok('unstacking removes the spines', !q('#rv-spines') && !q('#rv-pane-a').classList.contains('rv-stacked'));
    // settings: classic style, then font sources
    click(qa('.rv-vault-bar .rv-ib').find(b => b.title === 'Settings')); await sleep(400);
    const nav = qa('#rv-settings *').concat(qa('.rvs-nav *')).find(el => el.textContent.trim() === 'Appearance' && el.children.length < 3);
    if (nav) { click(nav); await sleep(300); }
    const selFor = v => qa('select').find(s => [...s.options].some(o => o.value === v));
    const style = selFor('classic'), fsrc = selFor('google');
    ok('Appearance has Interface style and Font source', !!style && !!fsrc);
    if (style) { style.value = 'classic'; style.dispatchEvent(new w.Event('change', { bubbles: true })); await sleep(100); }
    ok('Classic style turns the Stitch layer off', !root.classList.contains('rv-st'));
    if (style) { style.value = 'stitch'; style.dispatchEvent(new w.Event('change', { bubbles: true })); await sleep(100); }
    if (fsrc) { fsrc.value = 'system'; fsrc.dispatchEvent(new w.Event('change', { bubbles: true })); await sleep(100); }
    ok('System fonts: no @font-face, no Google link', root.dataset.rvFonts === 'system' && q('#rv-font-faces').textContent === '' && !q('#rv-font-google'));
    if (fsrc) { fsrc.value = 'google'; fsrc.dispatchEvent(new w.Event('change', { bubbles: true })); await sleep(100); }
    ok('Google Fonts: link added', !!q('#rv-font-google') && /fonts\.googleapis\.com/.test(q('#rv-font-google').href));
    if (fsrc) { fsrc.value = 'bundled'; fsrc.dispatchEvent(new w.Event('change', { bubbles: true })); await sleep(100); }
    ok('back to bundled', !q('#rv-font-google') && /@font-face/.test(q('#rv-font-faces').textContent));
    d.dispatchEvent(new w.KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); await sleep(200);
    // vault menu and manage vaults
    click(q('#vault-switcher-btn')); await sleep(200);
    ok('vault menu lists your vault (checked) and the sandbox', /check.*vtest/.test(menuItems()[0] || '') && menuItems().some(t => /Rust Vault Sandbox/.test(t)), menuItems().join(' | '));
    click(qa('#rv-vh-menu .rv-menu-item').find(b => /Manage vaults/.test(b.textContent))); await sleep(200);
    ok('Manage vaults lists both, current marked', qa('#vault-list .rv-vault-entry').length === 2 && /vtest/.test(q('#vault-list .rv-vault-entry.current').textContent));
    q('#vault-manager-modal').hidden = true;
    w.localStorage.setItem('rv-last-file', 'Ideas.md');
    click(q('#rv-st-badge')); await sleep(200);
    click(qa('#rv-vh-menu .rv-menu-item').find(b => /Sandbox/.test(b.textContent))); await sleep(1500);
    const i = await info();
    ok('choosing the sandbox switches the server', i.sandbox === true && i.name === 'Rust Vault Sandbox');
    ok('…saving this vault\'s open-file state', JSON.parse(w.localStorage.getItem('rv-state:' + i.mainPath) || '{}')['rv-last-file'] === 'Ideas.md' && !w.localStorage.getItem('rv-last-file') && w.localStorage.getItem('rv-sandbox-from') === i.mainPath);
  }
  const after = errors.filter(x => !/getClientRects|getBoundingClientRect|Not implemented/.test(x));
  ok('no errors', !after.length, after.join(' || '));
  console.log(fail ? fail + ' FAILED' : 'all passed'); process.exit(0);
}, 4000);
