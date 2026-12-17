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
w.Element.prototype.scrollIntoView = w.Element.prototype.scrollIntoView || function () {};
w.Element.prototype.getClientRects = w.Element.prototype.getClientRects || function () { return []; };

const sleep = ms => new Promise(r => setTimeout(r, ms));
const fs2 = require('fs'), V = process.env.RV_TEST_VAULT;
let fail = 0; const ok = (n, c, extra) => { console.log((c ? 'ok   ' : 'FAIL ') + n + (extra !== undefined ? '  [' + extra + ']' : '')); if (!c) fail++; };
setTimeout(async () => {
  const d = w.document, q = s => d.querySelector(s), qa = s => [...d.querySelectorAll(s)];
  const answer = async v => { const i = q('.rv-modal-body input'); if (!i) return false; i.value = v; i.dispatchEvent(new w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); await sleep(150); return true; };
  const rclick = async sel => { const el = q(sel); el.dispatchEvent(new w.MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 50, clientY: 50 })); await sleep(50); return qa('.rv-ctx .rv-menu-item').map(b => b.children[1].textContent); };
  const choose = async label => { const b = qa('.rv-ctx .rv-menu-item').find(b => b.children[1].textContent === label); b.click(); await sleep(100); };
  // Embeds in Live Preview
  q('#sidebar .sidebar-file[data-file="Links.md"]').click(); await sleep(2500);
  const slots = qa('#rv-cm-mount .rvb-embed-slot');
  ok('![[Books.base]] embeds a live table', slots.length === 2 && !!slots[0].querySelector('.rvb-table'), slots.length);
  ok('![[Books.base#Short]] embeds that view', !!(slots[1] && slots[1].querySelector('.rvb-list')) && slots[1].querySelectorAll('.rvb-list li').length === 1);
  ok('![[Board.canvas]] embeds a canvas card', !!q('#rv-cm-mount .rv-canvas-embed'));
  // Clicking inside the embedded table must not reveal the source
  const th = slots[0] && slots[0].querySelector('th[data-col]');
  if (th) { th.dispatchEvent(new w.MouseEvent('mousedown', { bubbles: true, cancelable: true })); th.click(); await sleep(200); }
  ok('clicking a header in an embedded base opens its menu (source not revealed)', !!q('.rvb-pop') && qa('#rv-cm-mount .rvb-embed-slot').length === 2);
  d.body.dispatchEvent(new w.MouseEvent('mousedown', { bubbles: true })); await sleep(50);
  // Reading view embeds
  await sleep(300);
  // Explorer context menu on a base
  const items = await rclick('#sidebar .sidebar-file[data-file="Books.base"]');
  ok('file menu has the Obsidian items', ['Open in new tab', 'Open to the right', 'Make a copy', 'Move file to...', 'Bookmark...', 'Copy link', 'Copy path', 'Rename...', 'Delete'].every(x => items.includes(x)), items.join(', '));
  await choose('Rename...'); await answer('Library'); await sleep(1500);
  ok('base renamed on disk', fs2.existsSync(V + 'Library.base') && !fs2.existsSync(V + 'Books.base'));
  const links = fs2.readFileSync(V + 'Links.md', 'utf8');
  ok('links to it updated (incl. #view)', links.includes('![[Library.base]]') && links.includes('![[Library.base#Short]]') && !links.includes('Books.base'), JSON.stringify(links.slice(0, 80)));
  ok('open note shows the updated links', /Library\.base/.test(q('#editor-textarea').value));
  ok('explorer shows the new name', !!q('#sidebar .sidebar-file[data-file="Library.base"]'));
  // Move canvas into a folder
  await rclick('#sidebar .sidebar-file[data-file="Board.canvas"]'); await choose('Move file to...'); await sleep(100);
  const opt = qa('.rv-modal-body button, .rv-modal-body [data-value], .rv-modal-body li').find(b => b.textContent.trim() === 'projects');
  if (opt) { opt.click(); await sleep(1500); }
  ok('canvas moved into projects/', fs2.existsSync(V + 'projects/Board.canvas'), opt ? '' : 'no folder option found: ' + qa('.rv-modal-body *').slice(0, 5).map(x => x.tagName + ':' + x.textContent.trim().slice(0, 20)).join(' | '));
  ok('bare link still resolves, so not rewritten', fs2.readFileSync(V + 'Links.md', 'utf8').includes('[[Board.canvas|the board]]'));
  // Copy a base
  await rclick('#sidebar .sidebar-file[data-file="Library.base"]'); await choose('Make a copy'); await sleep(1200);
  ok('Make a copy creates "Library 1.base" with the same views', fs2.existsSync(V + 'Library 1.base') && /name: Short/.test(fs2.readFileSync(V + 'Library 1.base', 'utf8')));
  // Open in right pane, then delete while open
  await rclick('#sidebar .sidebar-file[data-file="Library 1.base"]'); await choose('Open to the right'); await sleep(1500);
  ok('Open to the right shows the base in the right pane', !!q('#rv-b-body .rvb-table') && /Library 1/.test(q('#rv-b-tabs .rv-b-tab.active').textContent));
  await rclick('#sidebar .sidebar-file[data-file="Library 1.base"]'); await choose('Delete'); await sleep(200);
  const conf = qa('button').find(b => /^Delete$/.test(b.textContent.trim()) && b.closest('.fixed')); if (conf) { conf.click(); }
  await sleep(1500);
  ok('delete moves it to .trash', !fs2.existsSync(V + 'Library 1.base') && fs2.existsSync(V + '.trash/Library 1.base'));
  ok('its right-pane tab became a New tab', !q('#rv-b-body .rvb-table') && /New tab/.test(q('#rv-b-tabs .rv-b-tab.active').textContent));
  // Open in new tab
  const n0 = qa('#tab-list>div').length;
  await rclick('#sidebar .sidebar-file[data-file="Ideas.md"]'); await choose('Open in new tab'); await sleep(1500);
  ok('Open in new tab adds a tab with the note', qa('#tab-list>div').length === n0 + 1 && /Ideas/.test(q('#editor-textarea').value || ''));
  // Folder menu: New base in folder
  const fitems = await rclick('[data-folder="projects"]');
  ok('folder menu', ['New note', 'New canvas', 'New base', 'Copy path'].every(x => fitems.includes(x)), fitems.join(', '));
  await choose('New base'); await answer('Projects DB'); await sleep(1500);
  ok('New base in folder is created there, filtered to the folder', fs2.existsSync(V + 'projects/Projects DB.base') && /inFolder\("projects"\)/.test(fs2.readFileSync(V + 'projects/Projects DB.base', 'utf8')));
  ok('and opens showing only that folder', !q('#base-view').hidden && qa('#base-view tbody tr[data-path]').every(r => r.dataset.path.startsWith('projects/')) && qa('#base-view tbody tr[data-path]').length > 0);
  // F2 rename on a base tab
  await w.eval; 
  // Go to file lists bases and canvases
  q('#open-quick-switcher').click(); await sleep(100);
  const qi = q('#qs-input'); qi.value = 'board'; qi.dispatchEvent(new w.Event('input', { bubbles: true })); await sleep(200);
  const hit = qa('[data-qs]').map(b => b.dataset.qs);
  ok('Go to file finds the canvas', hit.includes('projects/Board.canvas'), hit.join(', '));
  qi.value = 'projects db'; qi.dispatchEvent(new w.Event('input', { bubbles: true })); await sleep(200);
  const hit2 = q('[data-qs="projects/Projects DB.base"]');
  ok('Go to file finds the base', !!hit2);
  if (hit2) { hit2.click(); await sleep(1200); }
  ok('choosing it opens the base', !q('#base-view').hidden);
  const after = errors.filter(x => !/getClientRects|getBoundingClientRect|Not implemented/.test(x));
  ok('no errors', !after.length, after.join(' || '));
  console.log(fail ? fail + ' FAILED' : 'all passed'); process.exit(0);
}, 4000);
