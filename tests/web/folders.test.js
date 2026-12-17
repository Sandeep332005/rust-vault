const { JSDOM, VirtualConsole } = require(process.env.JSDOM_PATH || 'jsdom');
const fs = require('fs');
const html = fs.readFileSync(process.argv[2], 'utf8');
const errors = [];
const vc = new VirtualConsole();
vc.on('jsdomError', e => errors.push('jsdomError: ' + (e.detail && e.detail.stack || e.stack || e.message).split('\n').slice(0, 3).join(' | ')));
vc.on('error', (...a) => errors.push('console.error: ' + a.map(x => x && x.stack ? x.stack.split('\n').slice(0, 2).join(' | ') : String(x)).join(' ')));
const store = false ? JSON.parse(fs.readFileSync(process.argv[3], 'utf8')) : {};
const dom = new JSDOM(html, {
  url: 'http://localhost:3077/' + (process.argv[3] || ''), runScripts: 'dangerously', virtualConsole: vc, pretendToBeVisual: true,
  beforeParse(w) {
    Object.entries(store).forEach(([k, v]) => w.localStorage.setItem(k, typeof v === 'string' ? v : JSON.stringify(v)));
    w.__reveal = []; w.__opened = []; w.__clip = [];
    w.fetch = (u, o) => { if (String(u).startsWith('/api/reveal')) { w.__reveal.push(String(u)); return Promise.resolve(new Response('{"ok":true}', { headers: { 'Content-Type': 'application/json' } })); } return fetch(new URL(u, 'http://localhost:3077/').href, o); };
    w.open = (u) => { w.__opened.push(u); return {}; };
    Object.defineProperty(w.navigator, 'clipboard', { value: { writeText: async t => { w.__clip.push(t); } }, configurable: true });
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


w.Element.prototype.scrollIntoView = w.Element.prototype.scrollIntoView || function () {};
const sleep = ms => new Promise(r => setTimeout(r, ms));
const fs2 = require('fs'), V = process.env.RV_TEST_VAULT;
let fail = 0; const ok = (n, c, extra) => { console.log((c ? 'ok   ' : 'FAIL ') + n + (extra !== undefined ? '  [' + extra + ']' : '')); if (!c) fail++; };
const dt = () => { const data = {}; return { data, effectAllowed: '', dropEffect: '', setData(k, v) { data[k] = v; }, getData(k) { return data[k] || ''; }, types: [] }; };
const fire = (el, type, x) => { const e = new w.Event(type, { bubbles: true, cancelable: true }); Object.defineProperty(e, 'dataTransfer', { value: x }); el.dispatchEvent(e); return e; };
setTimeout(async () => {
  const d = w.document, q = s => d.querySelector(s), qa = s => [...d.querySelectorAll(s)];
  const folderBtn = p => q('#sidebar [data-folder="' + p + '"]');
  const answer = async v => { const i = q('.rv-modal-body input'); if (!i) return false; i.value = v; i.dispatchEvent(new w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); await sleep(250); return true; };
  const rclick = async el => { el.dispatchEvent(new w.MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 40, clientY: 40 })); await sleep(50); return qa('.rv-ctx .rv-menu-item').map(b => b.children[1].textContent); };
  const choose = async label => { const b = qa('.rv-ctx .rv-menu-item').find(b => b.children[1].textContent === label); b.click(); await sleep(120); };
  const confirmYes = async () => { const c = qa('button').find(b => /^Delete$/.test(b.textContent.trim()) && b.closest('.fixed')); if (c) c.click(); await sleep(1500); };
  const drag = async (src, dst) => { const x = dt(); fire(src, 'dragstart', x); const over = fire(dst, 'dragover', x); const accepted = over.defaultPrevented; fire(dst, 'drop', x); fire(src, 'dragend', x); await sleep(1800); return { accepted, x }; };
  // empty folder visible
  const es = folderBtn('projects/empty-sub');
  ok('empty folder shows in the explorer', !!es, '');
  ok('…with a count of 0 and no stray marker row', es && es.lastElementChild.textContent === '0' && !qa('#sidebar .sidebar-file').some(b => /rvdir/.test(b.dataset.file)));
  ok('parent count unaffected by the marker', folderBtn('projects').lastElementChild.textContent === String(fs2.readdirSync(V + 'projects').filter(f => !f.startsWith('.') && fs2.statSync(V + 'projects/' + f).isFile()).length), folderBtn('projects').lastElementChild.textContent);
  // New folder (toolbar command)
  w.eval; q('#sidebar') && null;
  const nfBtn = qa('button[title="New folder"]')[0]; nfBtn.click(); await sleep(80); await answer('Areas'); await sleep(800);
  ok('New folder creates a real empty folder', fs2.existsSync(V + 'Areas') && fs2.statSync(V + 'Areas').isDirectory() && fs2.readdirSync(V + 'Areas').length === 0 && !!folderBtn('Areas'));
  // folder menu
  const items = await rclick(folderBtn('projects'));
  ok('folder menu', ['New note', 'New folder', 'New canvas', 'New base', 'Move folder to...', 'Copy path', 'Rename...', 'Delete'].every(x => items.includes(x)), items.join(' | '));
  d.body.dispatchEvent(new w.MouseEvent('mousedown', { bubbles: true }));
  // open a note inside, then rename its folder
  q('#sidebar .sidebar-file[data-file="projects/Learning Rust.md"]').click(); await sleep(1500);
  await rclick(folderBtn('projects')); await choose('Rename...'); await answer('Work'); await sleep(2000);
  ok('Rename folder moves it on disk', fs2.existsSync(V + 'Work/Learning Rust.md') && !fs2.existsSync(V + 'projects'));
  ok('the open note follows (tab title and editor)', /# Learning Rust/.test(q('#editor-textarea').value) && qa('#tab-list>div').some(t => /Learning Rust/.test(t.textContent)));
  ok('explorer shows the renamed folder, open', !!folderBtn('Work') && !!q('#sidebar .sidebar-file[data-file="Work/Learning Rust.md"]'));
  ok('its empty subfolder came along', !!folderBtn('Work/empty-sub'));
  // drag a folder into another
  let r = await drag(folderBtn('Work'), folderBtn('Areas'));
  ok('drag folder onto folder: allowed', r.accepted);
  ok('…and moves it', fs2.existsSync(V + 'Areas/Work/Learning Rust.md') && !fs2.existsSync(V + 'Work'));
  // folder into its own child is refused
  r = await drag(folderBtn('Areas'), folderBtn('Areas/Work'));
  ok('drag folder into its own subfolder: refused', !r.accepted && fs2.existsSync(V + 'Areas/Work'));
  // drag a file into a folder, then back to root via blank space
  r = await drag(q('#sidebar .sidebar-file[data-file="Ideas.md"]'), folderBtn('Areas'));
  ok('drag file onto folder moves it', r.accepted && fs2.existsSync(V + 'Areas/Ideas.md'));
  ok('the drag carries a [[link]] for dropping into a note', r.x.data['text/plain'] === '[[Ideas]]', r.x.data['text/plain']);
  const blank = h => { const s = q('#sidebar'); return s; };
  r = await drag(q('#sidebar .sidebar-file[data-file="Areas/Ideas.md"]'), q('#sidebar'));
  ok('drag file onto blank explorer space moves it to the root', r.accepted && fs2.existsSync(V + 'Ideas.md'));
  r = await drag(q('#sidebar .sidebar-file[data-file="Ideas.md"]'), q('#sidebar'));
  ok('dropping where it already is does nothing', !r.accepted);
  // canvas drag carries an embed
  const x2 = dt(); fire(q('#sidebar .sidebar-file[data-file="Board.canvas"]'), 'dragstart', x2); fire(q('#sidebar .sidebar-file[data-file="Board.canvas"]'), 'dragend', x2);
  ok('dragging a canvas carries ![[Board.canvas]]', x2.data['text/plain'] === '![[Board.canvas]]');
  // delete folder
  await rclick(folderBtn('Areas')); await choose('Delete'); await confirmYes();
  ok('Delete folder moves it to .trash', !fs2.existsSync(V + 'Areas') && fs2.existsSync(V + '.trash/Areas/Work/Learning Rust.md'));
  ok('tabs for files in it became New tabs', !qa('#tab-list>div').some(t => /Learning Rust/.test(t.textContent)));
  ok('explorer no longer lists them', !q('#sidebar [data-folder="Areas"]') && !qa('#sidebar .sidebar-file').some(b => b.dataset.file.startsWith('Areas/')));
  // blank-space menu
  const bl = await rclick(q('#sidebar'));
  ok('right-click blank explorer space: New note / New folder', bl.join('|') === 'New note|New folder', bl.join('|'));
  d.body.dispatchEvent(new w.MouseEvent('mousedown', { bubbles: true }));
  // New tab "..." menu
  q('#btn-new-tab').click(); await sleep(300);
  q('#rv-view-header button[title="More options"]').click(); await sleep(60);
  const nt = qa('#rv-vh-menu > .rv-menu-item').map(b => b.children[1].textContent);
  ok('New tab "..." menu is Split right / Split down', nt.join('|') === 'Split right|Split down', nt.join('|'));
  qa('#rv-vh-menu > .rv-menu-item')[1].click(); await sleep(600);
  ok('Split down from a New tab stacks a New tab below', q('#rv-center').classList.contains('rv-split-down') && /New tab/.test(q('#rv-b-tabs .rv-b-tab.active').textContent));
  const after = errors.filter(x => !/getClientRects|getBoundingClientRect|Not implemented/.test(x));
  ok('no errors', !after.length, after.join(' || '));
  console.log(fail ? fail + ' FAILED' : 'all passed'); process.exit(0);
}, 4000);
