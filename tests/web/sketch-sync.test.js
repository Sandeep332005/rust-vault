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
    w.Element.prototype.setPointerCapture = function () {}; w.Element.prototype.releasePointerCapture = function () {};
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
  const api = (u, o) => fetch('http://localhost:3077' + u, o);
  const { execFileSync } = require('child_process');

  // ---- Right pane: closing its last tab closes the split, and it stays closed after a reload ----
  const paneOpen = () => JSON.parse(w.localStorage.getItem('rv-pane-b') || '{}').open;
  ok('right pane starts open', paneOpen() === true);
  for (let i = 0; i < 4 && qa('.rv-b-tab .rv-b-tab-x').length; i++) { click(qa('.rv-b-tab .rv-b-tab-x')[0]); await sleep(100); }
  const st = JSON.parse(w.localStorage.getItem('rv-pane-b') || '{}');
  ok('closing the last right tab closes the split', st.open === false && st.closedByUser === true && st.tabs.length === 0, JSON.stringify(st).slice(0, 120));

  // ---- Sketch files ----
  const mk = await (await api('/api/sketch?path=Draw.sketch', { method: 'POST', body: '' })).json();
  const mk2 = await (await api('/api/sketch?path=Draw.sketch', { method: 'POST', body: '' })).json();
  ok('creating a sketch never overwrites', mk.path === 'Draw.sketch' && mk2.path === 'Draw 1.sketch', mk.path + ' / ' + mk2.path);
  ok('a sketch must be an object with elements', (await api('/api/sketch?path=Draw.sketch', { method: 'PUT', body: '[1]' })).status === 400);
  ok('only .sketch paths', (await api('/api/sketch?path=Welcome.md', { method: 'PUT', body: '{"elements":[]}' })).status === 400);
  ok('no paths outside the vault', (await api('/api/sketch?path=' + encodeURIComponent('../x.sketch'), { method: 'POST', body: '' })).status === 400);
  ok('cross-origin sketch save refused', (await api('/api/sketch?path=Draw.sketch', { method: 'PUT', body: '{"elements":[]}', headers: { Origin: 'http://evil.example' } })).status >= 400);

  const ntBtn = qa('.rv-nt-btn').find(b => /New sketch/.test(b.textContent));
  ok('New tab page offers New sketch', !!ntBtn);
  click(ntBtn); await sleep(800);
  const sk = q('#sketch-view');
  ok('New sketch creates Untitled.sketch and opens it', fs2.existsSync(V + 'Untitled.sketch') && sk && !sk.hidden && w.rvSketchDebug().path === 'Untitled.sketch' && w.rvSketchDebug().tool === 'rect');
  w.openFile('Draw.sketch'); await sleep(500);
  ok('a sketch opens in its own view', sk && !sk.hidden && q('#workspace-view').hidden && !!q('#sketch-view .rvsk-svg'));
  ok('the explorer marks sketches', !!q('#sidebar .sidebar-file[data-file="Draw.sketch"] .rv-file-badge'), q('#sidebar .sidebar-file[data-file="Draw.sketch"]') ? 'row' : 'no row');
  const svg = q('#sketch-view .rvsk-svg');
  const ptr = (type, x, y, extra) => svg.dispatchEvent(new w.MouseEvent(type, Object.assign({ bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0 }, extra || {})));
  const key = (k, extra) => d.dispatchEvent(new w.KeyboardEvent('keydown', Object.assign({ key: k, bubbles: true, cancelable: true }, extra || {})));
  const dbg = () => w.rvSketchDebug();
  key('v'); ok('V picks the select tool', dbg().tool === 'select');
  key('r'); ok('R picks the rectangle tool', dbg().tool === 'rect');
  ptr('pointerdown', 100, 100); ptr('pointermove', 160, 140); ptr('pointermove', 200, 160); ptr('pointerup', 200, 160);
  let el = dbg().els[0]; const x0 = el.x;
  ok('dragging draws a rectangle', dbg().els.length === 1 && el.t === 'rect' && Math.round(el.w) === 100 && Math.round(el.h) === 60, JSON.stringify(el));
  ok('after drawing, the shape is selected and the tool returns to select', dbg().tool === 'select' && dbg().sel[0] === el.id);
  ok('the properties panel shows for the selection', !q('#sketch-view .rvsk-props').hidden);
  click(q('#sketch-view .rvsk-props [data-k="stroke"][data-v="#2563A8"]'));
  ok('a stroke colour applies to the selection', dbg().els[0].stroke === '#2563A8');
  ptr('pointerdown', 150, 130); ptr('pointermove', 170, 150); ptr('pointerup', 170, 150);
  ok('dragging a shape moves it', Math.round(dbg().els[0].x) === Math.round(x0) + 20, dbg().els[0].x + ' vs ' + x0);
  key('a'); ptr('pointerdown', 300, 300); ptr('pointermove', 420, 300); ptr('pointerup', 420, 300);
  ok('an arrow is drawn with a head at the end', dbg().els.length === 2 && dbg().els[1].t === 'arrow' && dbg().els[1].eh === 'arrow');
  key('p'); ptr('pointerdown', 50, 400); [60, 70, 80, 95].forEach(x => ptr('pointermove', x, 400 + x / 10)); ptr('pointerup', 95, 410);
  ok('the pen draws a freehand line', dbg().els[2] && dbg().els[2].t === 'pen' && dbg().els[2].pts.length >= 4);
  ok('shapes render as hand-drawn paths', qa('#sketch-view .rvsk-els path').length >= 3 && /C/.test(q('#sketch-view .rvsk-els path').getAttribute('d')));
  key('z', { metaKey: true });
  ok('⌘Z undoes', dbg().els.length === 2);
  key('z', { metaKey: true, shiftKey: true });
  ok('⇧⌘Z redoes', dbg().els.length === 3);
  key('Escape'); key('a', { metaKey: true }); key('d', { metaKey: true });
  ok('⌘A then ⌘D duplicates everything', dbg().els.length === 6);
  key('Backspace');
  ok('Delete removes the selection', dbg().els.length === 3);
  await sleep(900);
  const saved = JSON.parse(fs2.readFileSync(V + '/Draw.sketch', 'utf8'));
  ok('the sketch is saved to the vault', saved.type === 'rust-vault-sketch' && saved.elements.length === 3 && saved.elements[0].stroke === '#2563A8');
  click(q('#sketch-view .rvsk-acts [data-a="export"]')); await sleep(600);
  ok('Export SVG writes a picture beside the sketch', fs2.existsSync(V + '/Draw.svg') && /^<svg[\s\S]*<path/.test(fs2.readFileSync(V + '/Draw.svg', 'utf8')));
  ok('export accepts only SVG', (await api('/api/sketch?export=svg&path=Draw.sketch', { method: 'POST', body: '<script>x</script>' })).status === 400);
  w.openFile('Welcome.md'); await sleep(400);
  ok('a note opens back in the note view', sk.hidden && !q('#workspace-view').hidden);

  // ---- GitHub sync ----
  let s = await (await api('/api/git/state')).json();
  ok('git state: not a repository yet', s.installed === true && s.repo === false, JSON.stringify(s).slice(0, 100));
  ok('cross-origin git setup refused', (await api('/api/git/setup?name=a&email=a@b.c', { method: 'POST', headers: { Origin: 'http://evil.example' } })).status >= 400 && !fs2.existsSync(V + '/.git'));
  ok('a bad email is refused and leaves no repository', (await api('/api/git/setup?name=Tess&email=nope', { method: 'POST' })).status === 400 && !fs2.existsSync(V + '/.git'));
  const setup = await api('/api/git/setup?name=Tess&email=tess%40example.com', { method: 'POST' });
  s = await (await api('/api/git/state')).json();
  ok('setup makes a repository with a first commit and a .gitignore', setup.ok && s.repo && s.commits.length === 1 && fs2.readFileSync(V + '/.gitignore', 'utf8').includes('.trash/'));
  for (const bad of ['notes', '-u https://x/y', '/tmp/repo', 'file:///tmp/x', 'ext::sh -c x']) ok('refuses remote ' + JSON.stringify(bad), (await api('/api/git/remote?url=' + encodeURIComponent(bad), { method: 'POST' })).status === 400);
  ok('links a GitHub address', (await api('/api/git/remote?url=' + encodeURIComponent('git@github.com:someone/notes.git'), { method: 'POST' })).ok);
  s = await (await api('/api/git/state')).json();
  ok('…and offers its web page', s.web === 'https://github.com/someone/notes');
  ok('schedule must be one of the choices', (await api('/api/git/settings?auto_minutes=7', { method: 'POST' })).status === 400);
  ok('schedule saves', (await api('/api/git/settings?auto_minutes=15', { method: 'POST' })).ok && (await (await api('/api/git/state')).json()).auto_minutes === 15);
  // A real first sync, against a local bare repository standing in for GitHub.
  const bare = require('path').join(require('os').tmpdir(), 'rv-bare-' + process.pid + '.git');
  execFileSync('git', ['init', '-q', '--bare', '-b', 'main', bare]);
  execFileSync('git', ['-C', V, 'remote', 'set-url', 'origin', bare]);
  fs2.writeFileSync(V + 'Synced.md', '# Synced\n');
  w.switchDesktopView('sync'); await sleep(500);
  ok('the Sync view shows five steps', qa('#rv-git .rvg-step').length === 5 && /Not synced yet/.test(q('#rv-git .rvg-pill').textContent), q('#rv-git .rvg-pill') && q('#rv-git .rvg-pill').textContent);
  ok('…and no made-up encryption claims', !/End-to-End|fingerprint/i.test(q('#sync-view').textContent));
  click(q('#rv-git [data-g="sync"]')); await sleep(1500);
  s = await (await api('/api/git/state')).json();
  ok('Sync now pushes and tracks the branch', s.upstream === 'origin/main' && execFileSync('git', ['--git-dir', bare, 'log', '--oneline']).toString().split('\n').filter(Boolean).length === 2 && execFileSync('git', ['--git-dir', bare, 'show', 'main:Synced.md']).toString() === '# Synced\n', JSON.stringify(s).slice(0, 160));
  ok('the schedule file stays on this computer', !execFileSync('git', ['-C', V, 'status', '--porcelain']).toString().includes('sync.json'));
  ok('…and the view shows it as connected', /Connected/.test(q('#rv-git .rvg-pill').textContent), q('#rv-git .rvg-pill').textContent);
  require('fs').rmSync(bare, { recursive: true, force: true });
  await api('/api/switch-vault?to=sandbox', { method: 'POST' });
  ok('the sandbox is never synced', (await api('/api/git/setup?name=a&email=a%40b.c', { method: 'POST' })).status === 400);
  await api('/api/switch-vault?to=main', { method: 'POST' });

  const after = errors.filter(x => !/getClientRects|getBoundingClientRect|Not implemented/.test(x));
  ok('no errors', !after.length, after.join(' || ').slice(0, 300));
  console.log(fail ? fail + ' FAILED' : 'all passed'); process.exit(0);
}, 4000);
