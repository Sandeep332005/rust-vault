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
    w.localStorage.setItem('rv-settings', JSON.stringify({ plugins: { 'slash-commands': true } }));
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
  const titles = () => qa('#tab-list > div').map(el => el.querySelector('.truncate').textContent);
  const bTitles = () => qa('#rv-b-tabs > div').map(el => el.textContent.replace(/close$/, '').replace(/^(hub|table_view)/, '').trim());
  const layout = list => [...list.children].forEach((el, i) => { el.getBoundingClientRect = () => ({ left: i * 100, right: i * 100 + 100, width: 100, top: 0, bottom: 30, height: 30 }); });
  const dragTo = async (src, dst, clientX) => {
    const x = dt(); fire(src, 'dragstart', x);
    const ov = new w.MouseEvent('dragover', { bubbles: true, cancelable: true, clientX }); Object.defineProperty(ov, 'dataTransfer', { value: x }); dst.dispatchEvent(ov);
    const dr = new w.MouseEvent('drop', { bubbles: true, cancelable: true, clientX }); Object.defineProperty(dr, 'dataTransfer', { value: x }); dst.dispatchEvent(dr);
    fire(src, 'dragend', x); await sleep(1500); return { accepted: ov.defaultPrevented, x };
  };
  // three tabs: Welcome, Ideas, Workflow
  const open = async f => { q('#btn-new-tab').click(); await sleep(200); q('#sidebar .sidebar-file[data-file="' + f + '"]').click(); await sleep(1200); };
  q('#sidebar .sidebar-file[data-file="Welcome.md"]').click(); await sleep(1200);
  await open('Ideas.md'); await open('Workflow.md');
  const before = titles();
  ok('setup: three note tabs', ['Welcome', 'Ideas', 'Workflow'].every(t => before.some(x => x.startsWith(t))), before.join(' | '));
  const idx = name => titles().findIndex(t => t.startsWith(name));
  layout(q('#tab-list'));
  const wEl = q('#tab-list').children[idx('Workflow')], firstX = idx('Welcome') * 100 + 10;
  let r = await dragTo(wEl, q('#tab-list').children[idx('Welcome')], firstX);
  ok('dragging a tab over the tab bar is allowed', r.accepted);
  ok('dropping Workflow on the left half of Welcome puts it first', idx('Workflow') < idx('Welcome'), titles().join(' | '));
  ok('the dragged tab carries a [[link]]', r.x.data['text/plain'] === '[[Workflow]]', r.x.data['text/plain']);
  ok('the editor still shows the active note', /\S/.test(q('#editor-textarea').value));
  // move a tab to the right pane
  layout(q('#tab-list')); layout(q('#rv-b-tabs'));
  const nB = q('#rv-b-tabs').children.length;
  r = await dragTo(q('#tab-list').children[idx('Ideas')], q('#rv-b-tabs').children[0], 10);
  ok('dragging a tab onto the other pane moves it there', idx('Ideas') < 0 && q('#rv-b-tabs').children.length === nB + 1 && /Ideas/.test(q('#rv-b-tabs').children[0].textContent), bTitles().join(' | '));
  ok('…and it is active there', /Ideas/.test(q('#rv-b-tabs .rv-b-tab.active').textContent));
  // and back
  layout(q('#tab-list')); layout(q('#rv-b-tabs'));
  r = await dragTo(q('#rv-b-tabs').children[0], q('#tab-list').children[0], 10000);
  ok('dragging it back to the left pane', idx('Ideas') === titles().length - 1 && !bTitles().some(t => /Ideas/.test(t)) && /Ideas/.test(q('#editor-textarea').value), titles().join(' | '));
  // graph tab refuses to leave
  layout(q('#tab-list')); layout(q('#rv-b-tabs'));
  const g = [...q('#rv-b-tabs').children].find(el => /hub/.test(el.textContent));
  r = await dragTo(g, q('#tab-list').children[0], 10);
  ok('the graph tab stays in the right pane', [...q('#rv-b-tabs').children].some(el => /hub/.test(el.textContent)));
  // explorer file onto the right pane tab bar opens it there
  layout(q('#rv-b-tabs'));
  r = await dragTo(q('#sidebar .sidebar-file[data-file="Reading List.md"]'), q('#rv-b-tabs').children[0], 10);
  ok('dropping an explorer file on a tab bar opens it in that pane', /Reading List/.test(q('#rv-b-tabs .rv-b-tab.active').textContent) && fs2.existsSync(V + 'Reading List.md'));
  // slash commands
  const content = q('#rv-cm-mount .cm-content');
  const view = content && content.cmTile && content.cmTile.root && content.cmTile.root.view;
  ok('test can reach the editor', !!view);
  if (view) {
    const end = view.state.doc.length;
    view.dispatch({ changes: { from: end, insert: '\n/tog' }, selection: { anchor: end + 5 }, userEvent: 'input.type' });
    await sleep(400);
    const opts = qa('.cm-tooltip-autocomplete li').map(li => li.textContent);
    ok('typing "/tog" opens the command list', opts.length > 0 && opts.some(o => /Toggle bold/.test(o)), opts.slice(0, 5).join(' | '));
    ok('hotkeys shown', opts.some(o => /Toggle bold.*⌘B/.test(o)));
    const li = qa('.cm-tooltip-autocomplete li').find(li => /^Toggle highlight/.test(li.textContent));
    li.dispatchEvent(new w.MouseEvent('mousedown', { bubbles: true, cancelable: true })); li.dispatchEvent(new w.MouseEvent('click', { bubbles: true }));
    await sleep(300);
    const txt = view.state.doc.toString();
    ok('picking one removes "/tog"', !/\/tog/.test(txt));
    ok('…and runs the command (highlight markers inserted)', /====\s*$/.test(txt) || /==\s*==/.test(txt), JSON.stringify(txt.slice(-12)));
  }
  const after = errors.filter(x => !/getClientRects|getBoundingClientRect|Not implemented/.test(x));
  ok('no errors', !after.length, after.join(' || '));
  console.log(fail ? fail + ' FAILED' : 'all passed'); process.exit(0);
}, 4000);
