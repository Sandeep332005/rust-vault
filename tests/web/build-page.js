// Turns the page the server sends into one jsdom can run offline: the editor bundle (and, for
// the map suite, the map bundle) inlined, other external scripts dropped, mermaid stubbed.
// Usage: node build-page.js <page.html> <assets dir> <out.html> [map|hook]
const fs = require('fs');
const [, , pagePath, assets, out, variant] = process.argv;
let html = fs.readFileSync(pagePath, 'utf8');
const editor = fs.readFileSync(assets + '/rv-editor.js', 'utf8');
const map = variant === 'map' ? fs.readFileSync(assets + '/rv-map.js', 'utf8') : '';
html = html.replace('<script src="/assets/rv-editor.js"></script>', () => '<script>' + editor + '</script>' + (map ? '<script>' + map + '</script>' : ''));
html = html.replace(/<script[^>]*\bsrc="[^"]*"[^>]*><\/script>/g, '');
html = html.replace('<head>', '<head><script>window.mermaid={initialize(){},run(){},render:async()=>({svg:""})};</script>');
// The graph-inspector suite needs to pick a graph node without a real canvas.
if (variant === 'hook') html = html.replace('  var selectedNode = null;', '  var selectedNode = null; window.__sel = n => { selectedNode = n; };');
fs.writeFileSync(out, html);
