import { _test } from '../src/live.js';
import { EditorState, EditorSelection } from '@codemirror/state';
import { markdown, markdownLanguage } from '@codemirror/lang-markdown';
const doc = `Top
> [!warning]- Watch **out**
> First line with [[Ideas]] and #tag
> - item
> - [x] done

> plain quote

![[Ideas]]
![[Ideas#Plans]]
Inline ![[Ideas]] here
![[doc.pdf]]
end`;
let fails = 0; const check = (n, c) => { console.log((c ? 'ok   ' : 'FAIL ') + n); if (!c) fails++; };
const opts = { resolveAsset: () => '/vault/doc.pdf', resolveLink: () => true, openLink() {}, renderEmbed: () => '<p>x</p>' };
function decos(cur) {
  const st = EditorState.create({ doc, selection: EditorSelection.cursor(cur), extensions: [markdown({ base: markdownLanguage })] });
  const set = _test.buildDecorations(st, opts); const L = []; const it = set.iter();
  while (it.value) { L.push({ from: it.from, to: it.to, w: it.value.spec.widget, cls: it.value.spec.class, block: it.value.spec.block }); it.next(); } return L;
}
const at = s => doc.indexOf(s);
let L = decos(0);
const co = L.find(d => d.w && d.w.constructor.name.includes('Callout'));
check('callout rendered as block widget', co && co.block && doc.slice(co.from, co.to).startsWith('> [!warning]') && doc.slice(co.from, co.to).endsWith('[x] done'));
check('callout type/fold/title/body', co && co.w.type === 'warning' && co.w.fold === '-' && co.w.title === 'Watch **out**' && co.w.body.length === 3 && co.w.body[1] === '- item');
check('nothing else decorated inside callout', !L.some(d => d !== co && d.from > co.from && d.from < co.to));
check('plain quote still a quote', L.some(d => d.cls === 'cm-rv-quote' && d.from === at('> plain')));
const em = L.filter(d => d.w && d.w.constructor.name.includes('Embed'));
check('whole-line note embed -> block widget', em.some(d => d.w.target === 'Ideas' && !d.w.section && d.block && doc.slice(d.from, d.to) === '![[Ideas]]'));
check('section embed keeps heading', em.some(d => d.w.section === 'Plans'));
check('inline embed: source kept, note rendered below its line', !em.some(d => d.from > at('Inline') && d.from < at(' here')) && L.some(d => d.cls === 'cm-rv-embed' && d.from > at('Inline') && d.from < at(' here')) && em.some(d => d.block && d.from === d.to && d.from === doc.indexOf('\n', at('Inline'))));
check('pdf embed', em.some(d => d.w.target === 'doc.pdf'));
L = decos(at('First line') + 3);
check('cursor in callout shows source with callout colour', !L.some(d => d.w && d.w.constructor.name.includes('Callout')) && L.filter(d => d.cls && d.cls.includes('cm-rv-callout-orange')).length === 4);
L = decos(at('![[Ideas]]') + 4);
check('cursor on embed: source + preview below', L.some(d => d.w && d.w.target === 'Ideas' && d.from === d.to && d.block));
const reps = decos(0).filter(d => d.from !== d.to && !d.cls).sort((a, b) => a.from - b.from);
check('no overlapping replacements', reps.every((d, i) => !i || d.from >= reps[i - 1].to));
console.log(fails ? fails + ' failed' : 'all passed'); process.exit(fails ? 1 : 0);
