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
  const sumText = (root, col) => { const td = root.querySelector('tfoot td[data-col="' + col + '"]'); return td ? td.textContent.trim() : null; };
  q('#sidebar .sidebar-file[data-file="Books2.base"]').click(); await sleep(1500);
  const bv = q('#base-view');
  ok('limit 2 shows 2 rows of 3', bv.querySelectorAll('tbody tr[data-path]').length === 2);
  ok('Sum covers all 3 matching notes, not just the 2 shown', sumText(bv, 'pages') === 'Sum 600', sumText(bv, 'pages'));
  ok('booleans show as checkboxes', bv.querySelectorAll('td[data-col=done] .rvb-check').length === 2);
  const pickSum = async (col, label) => { bv.querySelector('tfoot td[data-col="' + col + '"]').click(); await sleep(50); const it = qa('.rvb-pop .rvb-menu-item').find(b => b.children[1].textContent === label); it.click(); await sleep(900); };
  await pickSum('pages', 'Average'); ok('Average', sumText(bv, 'pages') === 'Average 200', sumText(bv, 'pages'));
  await pickSum('pages', 'Median'); ok('Median', sumText(bv, 'pages') === 'Median 200', sumText(bv, 'pages'));
  await pickSum('pages', 'Range'); ok('Range', sumText(bv, 'pages') === 'Range 200', sumText(bv, 'pages'));
  await pickSum('done', 'Checked'); ok('Checked', sumText(bv, 'done') === 'Checked 2', sumText(bv, 'done'));
  await pickSum('finished', 'Latest'); ok('Latest date', sumText(bv, 'finished') === 'Latest 2025-03-01', sumText(bv, 'finished'));
  await pickSum('finished', 'Date range'); ok('Date range', sumText(bv, 'finished') === 'Date range 59 days', sumText(bv, 'finished'));
  await pickSum('file.name', 'Unique'); ok('Unique on names', sumText(bv, 'file.name') === 'Unique 3', sumText(bv, 'file.name'));
  const saved = fs2.readFileSync(V + "Books2.base", 'utf8');
  ok('summaries saved in the view', /summaries:\s+pages: Range\s+done: Checked\s+finished: Date range\s+file\.name: Unique/.test(saved), saved.split('summaries:')[1]);
  await pickSum('done', 'None'); ok('None clears it', /Summarize/.test(sumText(bv, 'done')) && !/done: Checked/.test(fs2.readFileSync(V + "Books2.base", 'utf8')));
  // custom summary formula (rvPrompt answered by filling the modal)
  bv.querySelector('tfoot td[data-col=pages]').click(); await sleep(50);
  qa('.rvb-pop .rvb-menu-item').find(b => /Custom summary/.test(b.textContent)).click(); await sleep(100);
  const answer = async v => { const i = q('.rv-modal-body input'); i.value = v; i.dispatchEvent(new w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); await sleep(150); };
  await answer('Max over 150'); await answer('values.sum('); 
  await sleep(900);
  ok('a bad custom formula shows Error, not a crash', /Error/.test(sumText(bv, 'pages')), sumText(bv, 'pages'));
  // fix it via the base file contents check, then a good one
  bv.querySelector('tfoot td[data-col=pages]').click(); await sleep(50);
  qa('.rvb-pop .rvb-menu-item').find(b => /Custom summary/.test(b.textContent)).click(); await sleep(100);
  await answer('Total'); await answer('values.sum() + 1'); await sleep(900);
  ok('custom summary formula with values', sumText(bv, 'pages') === 'Total 601', sumText(bv, 'pages'));
  ok('custom summary saved at base level', /summaries:\s+Max over 150: values\.sum\(\s+Total: values\.sum\(\) \+ 1/.test(fs2.readFileSync(V + "Books2.base", 'utf8')));
  // right pane
  bv.querySelector('[data-act=split]').click(); await sleep(1500);
  const pb = q('#rv-b-body');
  ok('base opens in the right pane', !!pb.querySelector('.rvb-table') && /Books/.test(q('#rv-b-tabs .rv-b-tab.active').textContent));
  ok('right-pane tab has the base icon', /table_view/.test(q('#rv-b-tabs .rv-b-tab.active').textContent));
  ok('right pane shows the same summary', sumText(pb, 'pages') === 'Total 601', sumText(pb, 'pages'));
  // change on the left updates the right
  await pickSum('pages', 'Max'); await sleep(600);
  ok('left change updates the right pane', sumText(pb, 'pages') === 'Max 300', sumText(pb, 'pages'));
  // explorer cmd+alt click opens a base in the right pane
  q('#sidebar .sidebar-file[data-file="Projects.base"]').dispatchEvent(new w.MouseEvent('click', { bubbles: true, metaKey: true, altKey: true })); await sleep(1500);
  ok('⌘⌥-click in explorer opens base in right pane', /Projects/.test(q('#rv-b-tabs .rv-b-tab.active').textContent) && pb.querySelectorAll('tbody tr[data-path]').length > 5);
  ok('two base tabs on the right (no reuse of the other base)', qa('#rv-b-tabs .rv-b-tab').filter(t => /table_view/.test(t.textContent)).length === 2);
  // new base from the right pane's New tab
  const before = fs2.readdirSync(V).filter(f => f.endsWith('.base')).length;
  const plusB = q('#rv-b-new') || qa('#rv-pane-b button').find(b => /add/.test(b.textContent) && /new tab/i.test(b.title));
  if (plusB) { plusB.click(); await sleep(300); }
  const nb = qa('#rv-b-body .rv-nt-btn').find(b => /New base/.test(b.textContent));
  ok('right pane New tab has New base', !!nb, plusB ? '' : 'no + button found');
  if (nb) { nb.click(); await sleep(1500); }
  ok('New base from the right pane creates and opens it there', fs2.readdirSync(V).filter(f => f.endsWith('.base')).length === before + 1 && !!pb.querySelector('.rvb-table'));
  const after = errors.filter(x => !/getClientRects|getBoundingClientRect|Not implemented/.test(x));
  ok('no errors', !after.length, after.join(' || '));
  console.log(fail ? fail + ' FAILED' : 'all passed'); process.exit(0);
}, 4000);
