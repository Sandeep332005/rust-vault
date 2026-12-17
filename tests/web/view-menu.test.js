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
setTimeout(async () => {
  const d = w.document, q = s => d.querySelector(s), qa = s => [...d.querySelectorAll(s)];
  if (process.argv[3]) {
    await sleep(1500);
    ok('pop-out window: html has rv-popout', d.documentElement.classList.contains('rv-popout'));
    ok('pop-out window opens the file', /# Learning Rust/.test(q('#editor-textarea').value || ''));
    ok('hash is cleared', w.location.hash === '');
    ok('no errors', !errors.filter(x => !/getClientRects|getBoundingClientRect|Not implemented/.test(x)).length);
    console.log(fail ? fail + ' FAILED' : 'all passed'); process.exit(0);
  }
  const more = () => q('#rv-view-header button[title="More options"]');
  const menu = async () => { d.body.dispatchEvent(new w.MouseEvent('mousedown', { bubbles: true })); await sleep(30); more().click(); await sleep(60); return qa('#rv-vh-menu > .rv-menu-item').map(b => b.children[1].textContent); };
  const pick = async label => { const b = qa('#rv-vh-menu > .rv-menu-item, .rv-submenu .rv-menu-item').find(b => b.children[1].textContent === label); if (!b) return false; if (b.querySelector('.rv-menu-chev') && b.querySelector('.rv-menu-chev').textContent === 'chevron_right') { b.dispatchEvent(new w.MouseEvent('mouseenter')); } else b.click(); await sleep(150); return true; };
  const answer = async v => { const i = q('.rv-modal-body input'); if (!i) return false; i.value = v; i.dispatchEvent(new w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); await sleep(200); return true; };
  q('#sidebar .sidebar-file[data-file="projects/Learning Rust.md"]').click(); await sleep(1800);
  let labels = await menu();
  const want = ['Backlinks in document', 'Reading view', 'Source mode', 'Split right', 'Split down', 'Open in new window', 'Rename...', 'Move file to...', 'Bookmark...', 'Merge entire file with...', 'Add file property', 'Export to PDF...', 'Find...', 'Replace...', 'Copy path', 'Open version history', 'Open linked view', 'Open in default app', (labels.includes('Reveal in Finder') ? 'Reveal in Finder' : 'Show in system explorer'), 'Reveal file in navigation', 'Delete file'];
  ok('menu has every item from Obsidian’s menu, in the same order', want.every((x, i) => labels.indexOf(x) >= 0 && (i === 0 || labels.indexOf(x) > labels.indexOf(want[i - 1]))), labels.join(' | '));
  ok('separators group it like Obsidian', qa('#rv-vh-menu > .rv-menu-sep').length >= 6, qa('#rv-vh-menu > .rv-menu-sep').length);
  await pick('Backlinks in document'); ok('Backlinks in document turns the setting on', JSON.parse(w.localStorage.getItem('rv-settings') || '{}').backlinksInDoc === true || (w.eval('rvSettings').backlinksInDoc === true));
  labels = await menu(); ok('…and shows a tick next time', !!qa('#rv-vh-menu .rv-menu-item').find(b => /Backlinks in document/.test(b.textContent) && /check/.test(b.textContent)));
  await pick('Reading view'); await sleep(300);
  ok('Reading view switches mode', !!q('.view-mode-btn[aria-pressed="true"][data-view-mode="preview"]'));
  labels = await menu(); ok('menu now offers Editing view', labels.includes('Editing view'));
  await pick('Editing view'); await sleep(300);
  await menu(); await pick('Source mode'); await sleep(300);
  ok('Source mode turns Live Preview off', !q('#rv-cm-mount .cm-rv-live') && !!q('#rv-cm-mount .cm-rv'));
  labels = await menu(); ok('menu now offers Live Preview', labels.includes('Live Preview'));
  await pick('Live Preview'); await sleep(300); ok('and back', !!q('#rv-cm-mount .cm-rv-live'));
  // Find / Replace
  await menu(); await pick('Find...'); await sleep(100);
  ok('Find... opens the search bar in the editor', !!q('#rv-cm-mount .cm-search') && d.activeElement && d.activeElement.name === 'search');
  await menu(); await pick('Replace...'); await sleep(100);
  ok('Replace... focuses the replace field', d.activeElement && d.activeElement.name === 'replace');
  // Add file property
  await menu(); await pick('Add file property'); await answer('rating'); await sleep(800);
  const lr = fs2.readFileSync(V + 'projects/Learning Rust.md', 'utf8');
  ok('Add file property writes "rating:" into the front matter', /^---\n[\s\S]*\nrating:\n---\n/.test(lr), JSON.stringify(lr.slice(0, 140)));
  ok('editor shows it', /\nrating:\n/.test(q('#editor-textarea').value));
  // Copy path submenu
  await menu(); await pick('Copy path'); await sleep(50);
  const subs = qa('.rv-submenu .rv-menu-item').map(b => b.children[1].textContent);
  ok('Copy path has a submenu', subs.join('|') === 'Copy Rust Vault URL|Copy file path|Copy system path', subs.join('|'));
  await pick('Copy system path'); await sleep(200);
  ok('Copy system path copies the absolute path', w.__clip.slice(-1)[0] === V + 'projects/Learning Rust.md' || w.__clip.slice(-1)[0] === V.replace(/\/$/, '') + '/projects/Learning Rust.md', w.__clip.slice(-1)[0]);
  await menu(); await pick('Copy path'); await pick('Copy Rust Vault URL'); await sleep(100);
  ok('Copy Rust Vault URL', w.__clip.slice(-1)[0] === 'http://localhost:3077/#open=projects%2FLearning%20Rust.md', w.__clip.slice(-1)[0]);
  // Open linked view
  await menu(); await pick('Open linked view'); await sleep(50);
  ok('Open linked view submenu', qa('.rv-submenu .rv-menu-item').map(b => b.children[1].textContent).join('|') === 'Open backlinks|Open outgoing links|Open outline|Open file properties|Open graph');
  await pick('Open outline'); await sleep(300);
  ok('Open outline shows the right sidebar on Outline', !q('#rv-right').hidden && /Outline/i.test((q('#right-panel-title') || q('#rv-right')).textContent));
  // Finder / default app (intercepted)
  await menu(); await (pick('Reveal in Finder').then(r => r || pick('Show in system explorer'))); await menu(); await pick('Open in default app'); await sleep(200);
  ok('Reveal in Finder / Open in default app call the server', w.__reveal.length === 2 && /reveal=1/.test(w.__reveal[0]) && !/reveal/.test(w.__reveal[1].split('?')[1].replace('path=', '')), w.__reveal.join(' , '));
  // Reveal in navigation
  await menu(); await pick('Reveal file in navigation'); await sleep(100);
  ok('Reveal file in navigation highlights it in the explorer', !!q('#sidebar .sidebar-file.rv-flash[data-file="projects/Learning Rust.md"]'));
  // Open in new window
  await menu(); await pick('Open in new window');
  ok('Open in new window opens a pop-out URL', /#open=projects%2FLearning%20Rust\.md&popout=1$/.test(w.__opened[0] || ''), w.__opened[0]);
  // Split down
  await menu(); await pick('Split down'); await sleep(1200);
  ok('Split down stacks the panes', q('#rv-center').classList.contains('rv-split-down') && !q('#rv-pane-b').hidden);
  ok('…with the note in the lower pane', /Learning Rust/.test(q('#rv-b-tabs .rv-b-tab.active').textContent));
  ok('direction is remembered', JSON.parse(w.localStorage.getItem('rv-pane-b')).dir === 'down');
  // Right pane menu
  q('#rv-b-actions button[title="More options"]').click(); await sleep(60);
  const bl = qa('#rv-vh-menu > .rv-menu-item').map(b => b.children[1].textContent);
  ok('right pane menu: same file items plus pane items', (bl.includes('Reading view') || bl.includes('Editing view')) && ['Split right', 'Add file property', 'Find...', 'Copy path', 'Delete file', 'Open in left pane', 'Close split pane'].every(x => bl.includes(x)), bl.join(' | '));
  await pick('Split right'); await sleep(600);
  ok('Split right goes back to side by side', !q('#rv-center').classList.contains('rv-split-down'));
  // Base tab menu
  q('#sidebar .sidebar-file[data-file="Books.base"]').click(); await sleep(1500);
  labels = await menu();
  ok('base tab menu: file items, no note-only items', ['Split right', 'Split down', 'Rename...', 'Copy path', 'Delete file'].every(x => labels.includes(x)) && !labels.includes('Find...') && !labels.includes('Add file property'), labels.join(' | '));
  d.body.dispatchEvent(new w.MouseEvent('mousedown', { bubbles: true }));
  // Delete from the view menu
  q('#sidebar .sidebar-file[data-file="Ideas.md"]').click(); await sleep(1500);
  await menu(); await pick('Delete file'); await sleep(200);
  const conf = qa('button').find(b => /^Delete$/.test(b.textContent.trim()) && b.closest('.fixed')); if (conf) conf.click(); await sleep(1200);
  ok('Delete file moves the note to .trash', !fs2.existsSync(V + 'Ideas.md') && fs2.existsSync(V + '.trash/Ideas.md'));
  const after = errors.filter(x => !/getClientRects|getBoundingClientRect|Not implemented/.test(x));
  ok('no errors', !after.length, after.join(' || '));
  console.log(fail ? fail + ' FAILED' : 'all passed'); process.exit(0);
}, 4000);
