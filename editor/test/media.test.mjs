import { _test } from '../src/live.js';
import { EditorState, EditorSelection } from '@codemirror/state';
import { markdown, markdownLanguage } from '@codemirror/lang-markdown';
const doc = `Intro
![cat pic|200](img/cat.png)
![[photo one.jpg|300]]
![[Other note]]
| Name | **Score** | Note |
|:-----|------:|:----:|
| Ann | 9 | [[Ideas]] |
| Bob \\| Jr | 7 | \`x|y\` |

after`;
let fails = 0; const check = (n, c) => { console.log((c ? 'ok   ' : 'FAIL ') + n); if (!c) fails++; };
const opts = { resolveAsset: (u, embed) => embed ? (u === 'photo one.jpg' ? '/vault/att/photo%20one.jpg' : null) : '/vault/' + u, resolveLink: () => true, openLink() {} };
function decos(cur) {
  const st = EditorState.create({ doc, selection: EditorSelection.cursor(cur), extensions: [markdown({ base: markdownLanguage })] });
  const set = _test.buildDecorations(st, opts); const L = []; const it = set.iter();
  while (it.value) { L.push({ from: it.from, to: it.to, w: it.value.spec.widget, cls: it.value.spec.class }); it.next(); } return L;
}
const at = s => doc.indexOf(s);
let L = decos(0);
const imgs = L.filter(d => d.w && 'src' in d.w);
check('md image replaced', imgs.some(d => d.w.src === '/vault/img/cat.png' && d.w.alt === 'cat pic' && d.w.width === 200 && doc.slice(d.from, d.to) === '![cat pic|200](img/cat.png)'));
check('embed image resolved with width', imgs.some(d => d.w.src === '/vault/att/photo%20one.jpg' && d.w.width === 300));
check('note embed not an image', !imgs.some(d => d.w.alt === 'Other note'));
const tbl = L.find(d => d.w && d.w.rows);
check('table replaced as one block', tbl && doc.slice(tbl.from, tbl.to).startsWith('| Name') && doc.slice(tbl.from, tbl.to).endsWith('`x|y` |'));
check('table rows (header+2)', tbl && tbl.w.rows.length === 3);
check('alignments', tbl && tbl.w.aligns.join() === 'left,right,center');
check('escaped pipe kept in cell', tbl && tbl.w.rows[2][0].text === 'Bob | Jr');
check('cell positions point at source', tbl && tbl.w.rows.every(r => r.every(c => doc.slice(c.pos, c.pos + Math.min(3, c.text.length)) === c.text.slice(0, 3).replace('Bob | Jr','Bob'))));
L = decos(at('cat.png'));
check('cursor on image shows source + preview below', !L.some(d => d.w && d.w.src && d.from !== d.to && d.from === at('![cat')) && L.some(d => d.w && d.w.src === '/vault/img/cat.png' && d.from === d.to));
L = decos(at('| Ann') + 2);
check('cursor in table shows source', !L.some(d => d.w && d.w.rows) && L.filter(d => d.cls === 'cm-rv-table-src').length === 4);
const reps = decos(0).filter(d => d.from !== d.to && !d.cls).sort((a, b) => a.from - b.from);
check('no overlapping replacements', reps.every((d, i) => !i || d.from >= reps[i - 1].to));
console.log(fails ? fails + ' failed' : 'all passed'); process.exit(fails ? 1 : 0);
