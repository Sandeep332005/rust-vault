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

// Give elements a size so Leaflet can lay out.
Object.defineProperty(w.HTMLElement.prototype, 'clientWidth', { get() { return 800; } });
Object.defineProperty(w.HTMLElement.prototype, 'clientHeight', { get() { return 500; } });
setTimeout(async () => {
  const d = w.document, q = s => d.querySelector(s), qa = s => [...d.querySelectorAll(s)];
  q('#sidebar .sidebar-file[data-file="Places.base"]').click(); await sleep(2000);
  const bv = q('#base-view');
  ok('map view renders a Leaflet map', !!bv.querySelector('.rvb-map.leaflet-container'));
  const pins = qa('#base-view .leaflet-marker-icon.rvb-pin');
  ok('3 valid coordinate formats -> 3 pins', pins.length === 3, pins.length);
  ok('2 invalid ones are reported, not pinned', /2 notes without/.test(bv.querySelector('.rvb-map-note').textContent), bv.querySelector('.rvb-map-note').textContent);
  const colors = pins.map(p => p.querySelector('span').getAttribute('style'));
  ok('pin colours from the "pin" property', colors.some(c => /#2e86de/.test(c)) && colors.some(c => /#00aa00/.test(c)) && colors.some(c => /7b0015/.test(c)), colors.join(' | '));
  ok('OpenStreetMap attribution shown', /OpenStreetMap/.test((bv.querySelector('.leaflet-control-attribution') || {}).textContent || ''));
  ok('tile layer points at tile.openstreetmap.org', [...bv.querySelectorAll('img.leaflet-tile')].every(i => i.src.startsWith('https://tile.openstreetmap.org/')) , bv.querySelectorAll('img.leaflet-tile').length + ' tiles');
  // popup + open note
  const london = pins.find(p => p.title === 'London');
  london.dispatchEvent(new w.MouseEvent('click', { bubbles: true })); await sleep(200);
  const pop = q('.leaflet-popup-content .rvb-popup');
  ok('clicking a pin opens a popup with the note and its properties', !!pop && /London/.test(pop.textContent) && /blue/.test(pop.textContent), pop && pop.textContent);
  if (pop) { pop.querySelector('[data-open]').click(); await sleep(1500); }
  ok('the popup link opens the note', /# London/.test(q('#editor-textarea').value || ''));
  // switch layout from the views menu on the table view
  q('#sidebar .sidebar-file[data-file="Places.base"]').click(); await sleep(1500);
  q('#base-view [data-act=views]').click(); await sleep(50);
  qa('.rvb-pop .rvb-menu-item').find(b => b.children[1].textContent === 'Table').click(); await sleep(500);
  ok('table view of the same base', qa('#base-view tbody tr[data-path]').length === 5);
  q('#base-view [data-act=views]').click(); await sleep(50);
  const showMap = qa('.rvb-pop .rvb-menu-item').find(b => b.children[1].textContent === 'Show as map');
  ok('views menu offers "Show as map"', !!showMap);
  showMap.click(); await sleep(1200);
  ok('switching a table to map works and is saved', qa('#base-view .leaflet-marker-icon').length === 3 && /- type: map\s+name: Table/.test(fs2.readFileSync(V + 'Places.base', 'utf8')));
  // embedded in a note
  q('#sidebar .sidebar-file[data-file="Trip.md"]').click(); await sleep(2500);
  ok('![[Places.base]] shows the map inside a note', qa('#rv-cm-mount .rvb-embed-slot .leaflet-marker-icon').length === 3);
  const after = errors.filter(x => !/getClientRects|getBoundingClientRect|Not implemented/.test(x));
  ok('no errors', !after.length, after.join(' || '));
  console.log(fail ? fail + ' FAILED' : 'all passed'); process.exit(0);
}, 4000);
