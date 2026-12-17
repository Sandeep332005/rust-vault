// Runs in jsdom-free mode: checks the API exists and the panel opens on a real EditorView.
import { JSDOM } from 'jsdom';
const dom = new JSDOM('<!DOCTYPE html><div id=m></div>', { pretendToBeVisual: true });
for (const k of ['window', 'document', 'navigator', 'MutationObserver', 'requestAnimationFrame', 'getComputedStyle', 'Node', 'HTMLElement', 'Element']) { try { globalThis[k] = dom.window[k]; } catch (_) { Object.defineProperty(globalThis, k, { value: dom.window[k], configurable: true }); } }
dom.window.Range.prototype.getClientRects = () => []; dom.window.Range.prototype.getBoundingClientRect = () => ({ left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 });
const { create } = await import('../src/live.js');
let fail = 0; const ok = (n, c) => { console.log((c ? 'ok   ' : 'FAIL ') + n); if (!c) fail++; };
const ed = create(document.getElementById('m'), { doc: 'hello world hello' });
ok('find() opens the search panel', ed.find() === true && !!document.querySelector('.cm-search'));
ok('search field focused', document.activeElement && document.activeElement.name === 'search');
ed.find(true);
ok('replace focuses the replace field', document.activeElement && document.activeElement.name === 'replace');
console.log(fail ? fail + ' FAILED' : 'all passed'); process.exit(fail ? 1 : 0);
