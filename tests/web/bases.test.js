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

const sleep = ms => new Promise(r => setTimeout(r, ms));
const fs2 = require('fs'), V = process.env.RV_TEST_VAULT;
let fail = 0; const ok = (n, c, extra) => { console.log((c ? 'ok   ' : 'FAIL ') + n + (extra !== undefined ? '  [' + extra + ']' : '')); if (!c) fail++; };
setTimeout(async () => {
  const d = w.document, q = s => d.querySelector(s), qa = s => [...d.querySelectorAll(s)];
  const startErr = errors.filter(x => !/getClientRects|getBoundingClientRect/.test(x));
  ok('page starts with no errors', !startErr.length, startErr.join(' || '));
  const bf = q('#sidebar .sidebar-file[data-file="Projects.base"]');
  ok('explorer lists the base with a BASE badge', bf && /BASE/.test(bf.textContent));
  bf.click(); await sleep(1500);
  ok('base tab opens', !q('#base-view').hidden && !!q('#base-view .rvb'));
  const notes = JSON.parse(await (await fetch('http://localhost:3077/api/notes-meta')).text()).filter(r => !r.path.startsWith('templates/'));
  let rows = qa('#base-view .rvb-table tbody tr[data-path]');
  ok('table shows every note outside templates/', rows.length === notes.length, rows.length + ' rows vs ' + notes.length);
  const heads = qa('#base-view .rvb-table th .rvb-th-label').map(x => x.textContent);
  ok('columns + display name', heads.join('|') === 'file name|tags|status|Last edited', heads.join('|'));
  const names = rows.map(r => r.querySelector('.rvb-name').textContent);
  ok('sorted by name ascending', names.join() === names.slice().sort((a, b) => a.localeCompare(b, undefined, { numeric: true, sensitivity: 'base' })).join(), names.slice(0, 4).join(', '));
  ok('result count shown', new RegExp('^' + notes.length + ' results').test(q('#base-view .rvb-results').textContent), q('#base-view .rvb-results').textContent);
  ok('tags render as pills', qa('#base-view td[data-col=tags] .rvb-pill').length > 0);
  ok('formula column has values', qa('#base-view td[data-col="formula.age"]').some(td => /ago|second/.test(td.textContent)));
  // switch views
  const pick = async label => { q('#base-view [data-act=views]').click(); await sleep(50); const it = qa('.rvb-pop .rvb-menu-item').find(b => b.children[1].textContent === label); if (it) it.click(); await sleep(400); return !!it; };
  await pick('Board');
  ok('cards view', qa('#base-view .rvb-card').length === notes.length, qa('#base-view .rvb-card').length);
  ok('cards grouped by folder', qa('#base-view .rvb-group-head').length >= 2, qa('#base-view .rvb-group-head').map(x => x.firstChild.textContent).join(' / '));
  await pick('Rust only');
  const rustN = notes.filter(r => r.tags.some(t => t === 'rust' || t.startsWith('rust/'))).length;
  ok('list view with view filter (has tag rust)', qa('#base-view .rvb-list li').length === rustN, qa('#base-view .rvb-list li').length + ' vs ' + rustN);
  await pick('All notes');
  // column menu: sort descending by status -> saved to the file
  qa('#base-view th[data-col=status]')[0].click(); await sleep(50);
  qa('.rvb-pop .rvb-menu-item').find(b => /Sort descending/.test(b.textContent)).click(); await sleep(900);
  ok('sort saved to Projects.base', /property: status\s+direction: DESC/.test(fs2.readFileSync(V + 'Projects.base', 'utf8')));
  ok('sort arrow on header', !!q('#base-view th[data-col=status] .rvb-th-sort'));
  // edit a cell -> front matter
  let td = q('#base-view tr[data-path="projects/Learning Rust.md"] td[data-col=status]');
  td.click(); await sleep(50);
  const inp = td.querySelector('input.rvb-input'); ok('cell becomes an input', !!inp);
  inp.value = 'active'; inp.dispatchEvent(new w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); await sleep(1200);
  const lr = fs2.readFileSync(V + 'projects/Learning Rust.md', 'utf8');
  ok('cell edit wrote "status: active" to the note', /^---\n[\s\S]*status: active[\s\S]*?\n---\n/.test(lr));
  ok('note body untouched', lr.includes('# Learning Rust'));
  ok('table shows the new value', /active/.test((q('#base-view tr[data-path="projects/Learning Rust.md"] td[data-col=status]') || {}).textContent));
  // filter panel: add "status is active" for this view
  q('#base-view [data-act=filter]').click(); await sleep(50);
  ok('filter panel has two scopes', qa('.rvb-pop .rvb-fsec').length === 2);
  qa('.rvb-pop .rvb-fsec[data-scope=view] [data-add=row]')[0].click(); await sleep(50);
  const row = qa('.rvb-pop .rvb-fsec[data-scope=view] .rvb-row')[0];
  row.querySelector('.rvb-prop').value = 'status'; row.querySelector('.rvb-op').value = 'is'; row.querySelector('.rvb-val').value = 'active';
  row.querySelector('.rvb-prop').dispatchEvent(new w.Event('change')); await sleep(900);
  rows = qa('#base-view .rvb-table tbody tr[data-path]');
  const activeN = notes.filter(r => r.path === 'projects/Learning Rust.md' || (r.properties || {}).status === 'active').length;
  ok('view filter status == "active" keeps exactly the active notes', rows.length === activeN, rows.map(r => r.dataset.path).join());
  ok('filter saved as expression', /status == "active"/.test(fs2.readFileSync(V + 'Projects.base', 'utf8')));
  qa('.rvb-pop .rvb-fsec[data-scope=view] .rvb-x')[0].click(); await sleep(900);
  ok('removing the filter brings rows back', qa('#base-view .rvb-table tbody tr[data-path]').length === notes.length);
  d.body.dispatchEvent(new w.MouseEvent('mousedown', { bubbles: true })); await sleep(20);
  // properties panel: add file.mtime column
  q('#base-view [data-act=props]').click(); await sleep(50);
  const mt = qa('.rvb-pop .rvb-prop-row').find(r => r.dataset.id === 'file.mtime'); mt.querySelector('input').click(); mt.querySelector('input').dispatchEvent(new w.Event('change')); await sleep(800);
  ok('property toggled into columns', !!q('#base-view th[data-col="file.mtime"]'));
  // search
  q('#base-view [data-act=search]').click(); await sleep(300);
  const si = q('#base-view .rvb-search'); si.value = 'learning'; si.dispatchEvent(new w.Event('input')); await sleep(600);
  const sr = qa('#base-view .rvb-table tbody tr[data-path]'); ok('search box filters rows to ones showing "learning"', sr.length > 0 && sr.length < notes.length && sr.every(r => /learning/i.test(r.textContent)), sr.map(r => r.dataset.path).join(', '));
  // open a note from the table
  q('#base-view tr[data-path="Ideas.md"]') ; q('#base-view .rvb-search').value=''; q('#base-view .rvb-search').dispatchEvent(new w.Event('input')); await sleep(600);
  q('#base-view tr[data-path="Ideas.md"] .rvb-note').click(); await sleep(1500);
  ok('clicking a name opens the note', q('#base-view').hidden && /Ideas/.test((q('#rv-cm-mount .cm-content') || {}).textContent || ''));
  // ```base block in a note (Live Preview)
  q('#sidebar .sidebar-file[data-file="Dashboard.md"]').click(); await sleep(2000);
  const wb = q('#rv-cm-mount .cm-rv-codewidget-base');
  const rustRows = wb ? wb.querySelectorAll('.rvb-table tbody tr[data-path]').length : -1;
  ok('```base block renders as a table in Live Preview', !!wb && rustRows === rustN, rustRows + ' vs ' + rustN);
  // New base from New tab
  q('#btn-new-tab').click(); await sleep(300);
  qa('#new-tab-page .rv-nt-btn').find(b => /New base/.test(b.textContent)).click(); await sleep(1500);
  ok('New base creates Untitled.base and opens it', fs2.existsSync(V + 'Untitled.base') && !q('#base-view').hidden && !!q('#base-view .rvb-table'));
  const after = errors.filter(x => !/getClientRects|getBoundingClientRect/.test(x));
  ok('no errors during all of the above', !after.length, after.join(' || '));
  console.log(fail ? fail + ' FAILED' : 'all passed'); process.exit(0);
}, 4000);
