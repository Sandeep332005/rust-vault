import { _test } from '../src/live.js';
import { EditorState, EditorSelection } from '@codemirror/state';
import { markdown, markdownLanguage } from '@codemirror/lang-markdown';

const doc = `---
tags: [rust, notes]
status: draft
---
# Welcome
Some **bold** and *em* and ~~gone~~ and \`code\` and ==hi== here.
See [[Ideas|my ideas]] and [[Missing]] and [site](https://example.com).
- item one
- [ ] task open
- [x] task done
> quote line
---
\`\`\`rust
let a = "[[not a link]]";
\`\`\`
#tag in text`;
let fails = 0;
const check = (name, cond) => { console.log((cond ? 'ok   ' : 'FAIL ') + name); if (!cond) fails++; };
function decos(cursor) {
  const state = EditorState.create({ doc, selection: EditorSelection.cursor(cursor), extensions: [markdown({ base: markdownLanguage })] });
  const set = _test.buildDecorations(state, { resolveLink: t => t === 'Ideas', openLink() {} });
  const list = []; const it = set.iter();
  while (it.value) { list.push({ from: it.from, to: it.to, spec: it.value.spec, cls: it.value.spec.class, widget: it.value.spec.widget }); it.next(); }
  return list;
}
const hiddenText = list => list.filter(d => !d.cls && d.from !== d.to && !d.spec.attributes).map(d => doc.slice(d.from, d.to));
const at = s => doc.indexOf(s);
const end = doc.length;

let L = decos(end); // cursor on the last line
const H = hiddenText(L);
check('front matter replaced by properties widget', L.some(d => d.from === 0 && d.widget && d.widget.constructor.name.includes('Props')));
check('heading # hidden', H.includes('# '));
check('heading line styled h1', L.some(d => d.cls && d.cls.includes('cm-rv-h1')));
check('bold ** hidden (both)', H.filter(x => x === '**').length === 2);
check('em * hidden', H.filter(x => x === '*').length === 2);
check('strike ~~ hidden', H.filter(x => x === '~~').length === 2);
check('inline code backticks hidden', H.filter(x => x === '`').length === 2);
check('highlight == hidden', H.filter(x => x === '==').length === 2);
check('wikilink [[Ideas|my ideas]] replaced by widget', L.some(d => d.widget && d.widget.label === 'my ideas' && d.widget.resolved === true));
check('unresolved wikilink flagged', L.some(d => d.widget && d.widget.label === 'Missing' && d.widget.resolved === false));
check('md link brackets+url hidden', H.includes('[') && H.includes('](https://example.com)'));
check('md link text marked with url', L.some(d => d.spec.attributes && d.spec.attributes['data-url'] === 'https://example.com'));
check('bullet replaced by widget', L.some(d => d.widget && d.widget.constructor.name.includes('Bullet')));
check('task checkboxes (open+done)', L.filter(d => d.widget && 'checked' in d.widget).map(d => d.widget.checked).join() === 'false,true');
check('quote mark hidden', H.includes('> '));
check('hr replaced', L.some(d => d.widget && d.widget.constructor.name.includes('Hr')));
check('wikilink inside code NOT rendered', !L.some(d => d.widget && d.widget.label === 'not a link'));
check('code block lines styled', L.filter(d => d.cls && d.cls.includes('cm-rv-codeblock')).length === 3);
check('tag marked', L.some(d => d.cls === 'cm-rv-tag' && doc.slice(d.from, d.to) === '#tag'));
const reps = L.filter(d => !d.cls && d.from !== d.to).sort((a, b) => a.from - b.from);
check('no overlapping hidden ranges', reps.every((d, i) => i === 0 || d.from >= reps[i - 1].to));

// Cursor inside the elements reveals their syntax.
L = decos(at('# Welcome') + 4);
check('cursor on heading reveals #', !hiddenText(L).includes('# '));
L = decos(at('**bold**') + 3);
check('cursor in bold reveals **', hiddenText(L).filter(x => x === '**').length === 0);
check('...but em still hidden', hiddenText(L).filter(x => x === '*').length === 2);
L = decos(at('[[Ideas') + 3);
check('cursor in wikilink shows source', !L.some(d => d.widget && d.widget.label === 'my ideas'));
L = decos(at('status'));
check('cursor in front matter shows raw', !L.some(d => d.widget && d.widget.constructor.name.includes('Props')));
check('front matter lines styled', L.filter(d => d.cls === 'cm-rv-fm').length === 4);
console.log(fails ? fails + ' failed' : 'all passed');
process.exit(fails ? 1 : 0);
