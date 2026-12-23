//! Browser tests for the core plugins added last: Unique note creator, Footnotes view,
//! Format converter, Audio recorder, Page preview, Web viewer, Slides and Workspaces.

mod common;
use common::*;

fn md_files(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.retain(|n| n.ends_with(".md"));
    v.sort();
    v
}

#[test]
fn writing_plugins_suite() {
    let mut env = TestEnv::start(TestOpts::default());
    let v = env.vault_dir.clone();

    // ---- Unique note creator ----
    let before = md_files(&v);
    let p = env.eval_str("return (await window.rvCorePlugins.uniqueNote()) || '';");
    assert!(p.len() == 15 && p.ends_with(".md") && p[..12].chars().all(|c| c.is_ascii_digit()), "unique note name: {p}");
    assert!(v.join(&p).exists());
    assert_eq!(md_files(&v).len(), before.len() + 1);
    assert!(env.wait_for(&format!("localStorage.getItem('rv-last-file') === {p:?}"), 4000));
    env.eval("window.rvCorePlugins.setting('uniqueFolder', 'zettel'); window.rvCorePlugins.setting('uniqueFormat', 'YYYY-MM-DD [note]');");
    let a = env.eval_str("return (await window.rvCorePlugins.uniqueNote()) || '';");
    let b = env.eval_str("return (await window.rvCorePlugins.uniqueNote()) || '';");
    assert!(a.starts_with("zettel/") && a.ends_with(" note.md"), "{a}");
    assert_eq!(b, a.replace(" note.md", " note 1.md"));
    assert_eq!(md_files(&v.join("zettel")).len(), 2);
    assert_eq!(env.api("POST", "/api/unique-note?t=yesterday", "", &[]).0, 400);
    assert_eq!(env.api("POST", &format!("/api/unique-note?t=2026-01-02T03:04:05&folder={}", url_encode("../out")), "", &[]).0, 400);
    assert_eq!(env.api("POST", "/api/unique-note?t=2026-01-02T03:04:05&format=[x/..]", "", &[]).0, 200);
    assert!(v.join("x-...md").exists() || v.join("x-..").exists() || md_files(&v).iter().any(|n| n.starts_with("x-")));

    // ---- Footnotes view ----
    let fn_doc = "# Notes\nA claim[^src] and another[^2].\nInline ^[quick aside] here.\n\n[^src]: The source\n[^2]: Second note\n[^spare]: Unused\n";
    env.api("POST", "/api/file?path=FN.md", fn_doc, &[]);
    let api: serde_json::Value = serde_json::from_str(&env.api("POST", "/api/footnotes", fn_doc, &[]).1).unwrap();
    assert_eq!(api.as_array().unwrap().len(), 4);
    env.eval("await window.loadFiles?.(); window.openFile('FN.md');");
    assert!(env.wait_for("document.getElementById('editor-textarea').value.includes('A claim')", 5000));
    env.eval("document.querySelector('#rv-right-tabs [data-right-panel=\"footnotes\"]').click();");
    assert!(env.wait_for("document.querySelectorAll('#right-panel-body .rv-fn').length === 4", 5000));
    let order = env.eval_str("return [...document.querySelectorAll('#right-panel-body .rv-fn-text')].map(x => x.textContent).join('|');");
    assert_eq!(order, "The source|Second note|quick aside|Unused");
    env.eval("document.querySelectorAll('#right-panel-body .rv-fn')[1].click();");
    let want = fn_doc.split('\n').take(5).map(|l| l.len() + 1).sum::<usize>();
    assert!(env.wait_for(&format!("document.getElementById('editor-textarea').selectionStart === {want}"), 3000), "footnote jump");
    assert!(env.eval_bool("return document.querySelector('#rv-right-tabs [data-right-panel=\"footnotes\"]').classList.contains('active');"));
    // Only the footnotes tab looks selected.
    assert!(env.eval_bool("return [...document.querySelectorAll('#rv-right-tabs .right-panel-btn')].filter(b => b.classList.contains('active') || b.classList.contains('bg-light-surface-variant')).length === 1;"));

    // ---- Format converter ----
    let roam = "^^hi^^ and {{[[TODO]]}} x\n#[[Big Idea]] [Book A](Book%20A.md)\n`^^code^^`\n";
    env.api("POST", "/api/file?path=Roam.md", roam, &[]);
    let dry = env.api_json("POST", "/api/convert?rules=roam-highlights&path=Roam.md", "");
    assert_eq!(dry["total"].as_u64(), Some(1));
    assert_eq!(std::fs::read_to_string(v.join("Roam.md")).unwrap(), roam);
    assert_eq!(env.api("POST", "/api/convert?rules=nope", "", &[]).0, 400);
    assert!(env.api("POST", "/api/convert?apply=1", "", &[("Origin", "http://evil.example")]).0 >= 400);
    assert_eq!(env.api_json("GET", "/api/convert/rules", "").as_array().unwrap().len(), 7);
    env.eval("await window.loadFiles?.(); window.openFile('Roam.md');");
    assert!(env.wait_for("document.getElementById('editor-textarea').value.includes('^^hi^^')", 5000));
    env.eval("window.rvCorePlugins.converter();");
    assert!(env.wait_for("!!document.querySelector('.rv-fc-scope')", 4000));
    env.eval(r#"const s = document.querySelector('.rv-fc-scope'); s.value = 'Roam.md'; s.dispatchEvent(new Event('change')); document.querySelector('[data-fc="check"]').click();"#);
    assert!(env.wait_for("/Found 4 changes in 1 note/.test(document.querySelector('.rv-fc-out').textContent)", 5000), "{}", env.eval_str("return document.querySelector('.rv-fc-out').textContent;"));
    env.eval(r#"document.querySelector('[data-fc="apply"]').click();"#);
    let confirm = "[...document.querySelectorAll('body > .fixed.inset-0')].filter(m => !m.hidden && m.querySelector('[data-x=ok]'))";
    assert!(env.wait_for(&format!("{confirm}.length === 1 && /Convert 1 note/.test({confirm}[0].textContent)"), 4000));
    env.eval(&format!("{confirm}[0].querySelector('[data-x=ok]').click();"));
    assert!(env.wait_for("/Converted 4 changes/.test(document.querySelector('.rv-fc-out').textContent)", 5000));
    assert_eq!(std::fs::read_to_string(v.join("Roam.md")).unwrap(), "==hi== and [ ] x\n#Big-Idea [[Book A]]\n`^^code^^`\n");
    let snaps: Vec<String> = std::fs::read_dir(v.join(".vault-history/Roam.md")).unwrap().flatten().map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
    assert!(snaps.iter().any(|c| c == roam), "no snapshot of the original note");
    assert!(env.wait_for("document.getElementById('editor-textarea').value.includes('==hi==')", 4000));
    env.eval("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));");
    assert!(env.wait_for("!document.querySelector('.rv-fc-scope')", 3000));

    // ---- Audio recorder ----
    assert_eq!(env.api("POST", "/api/attachment?path=x.exe", "MZ", &[]).0, 400);
    assert_eq!(env.api("POST", &format!("/api/attachment?path={}", url_encode("../a.webm")), "x", &[]).0, 400);
    assert!(env.api("POST", "/api/attachment?path=a.webm", "x", &[("Origin", "http://evil.example")]).0 >= 400);
    env.api("POST", "/api/file?path=Rec.md", "# Rec\n", &[]);
    env.eval("await window.loadFiles?.(); window.openFile('Rec.md');");
    assert!(env.wait_for("document.getElementById('editor-textarea').value.startsWith('# Rec')", 5000));
    env.eval("window.rvCorePlugins.jumpToLine(1);");
    assert!(env.eval_bool("return await window.rvCorePlugins.recStart();"), "recording did not start");
    assert!(env.wait_for("!!document.querySelector('#rv-rec .rv-rec-dot')", 3000));
    env.sleep_ms(1600);
    env.eval("window.rvCorePlugins.recStop();");
    assert!(env.wait_for("!!window.rvLastRecording", 6000), "recording was not saved");
    let rec = env.eval_str("return window.rvLastRecording;");
    assert!(rec.starts_with("Recording ") && rec.ends_with(".webm"), "{rec}");
    assert!(std::fs::metadata(v.join(&rec)).unwrap().len() > 200);
    assert!(env.eval_bool(&format!("return document.getElementById('editor-textarea').value.includes('![[{rec}]]');")));
    assert!(!env.eval_bool("return !!document.querySelector('#rv-rec');"));
    let (st, _) = env.api("GET", &format!("/vault/{}", url_encode(&rec)), "", &[]);
    assert_eq!(st, 200);

    let errs = env.filtered_errors();
    assert!(errs.is_empty(), "writing plugins errors: {errs:?}");
}

#[test]
fn views_plugins_suite() {
    let mut env = TestEnv::start(TestOpts::default());
    let v = env.vault_dir.clone();
    let port = env.port;

    // ---- Page preview ----
    env.api("POST", "/api/file?path=PP.md", "# PP\nSee [[Book A]] and [[Book B]] here.\n", &[]);
    env.eval("await window.loadFiles?.(); window.openFile('PP.md');");
    assert!(env.wait_for("document.getElementById('editor-textarea').value.includes('See [[Book A]]')", 5000));
    env.eval(r#"document.querySelector('[data-view-mode="preview"]').click();"#);
    assert!(env.wait_for(r#"!!document.querySelector('#preview-content .rv-ilink[data-link="Book A"]')"#, 5000));
    // Without ⌘ nothing appears (the default asks for it).
    env.eval(r#"document.querySelector('#preview-content .rv-ilink[data-link="Book B"]').dispatchEvent(new MouseEvent('mouseover', { bubbles: true }));"#);
    env.sleep_ms(700);
    assert!(!env.eval_bool("return !!document.querySelector('.rv-pp');"));
    env.eval(r#"document.querySelector('#preview-content .rv-ilink[data-link="Book A"]').dispatchEvent(new MouseEvent('mouseover', { bubbles: true, metaKey: true }));"#);
    assert!(env.wait_for("!!document.querySelector('.rv-pp .rv-pp-body h1') && document.querySelector('.rv-pp .rv-pp-body h1').textContent.includes('Book A')", 4000), "no page preview");
    assert_eq!(env.eval_str("return document.querySelector('.rv-pp .rv-pp-title').textContent;"), "Book A");
    env.eval("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));");
    assert!(env.wait_for("!document.querySelector('.rv-pp')", 2000));
    env.eval("window.rvCorePlugins.setting('previewRequireMod', false);");
    env.eval(r#"document.querySelector('#preview-content .rv-ilink[data-link="Book B"]').dispatchEvent(new MouseEvent('mouseover', { bubbles: true }));"#);
    assert!(env.wait_for("!!document.querySelector('.rv-pp') && document.querySelector('.rv-pp').dataset.path === 'Book B.md'", 4000));
    env.eval("document.querySelector('.rv-pp .rv-pp-title').click();");
    assert!(env.wait_for("localStorage.getItem('rv-last-file') === 'Book B.md' && !document.querySelector('.rv-pp')", 4000));
    env.eval(r#"document.querySelector('[data-view-mode="split"]').click();"#);

    // ---- Web viewer ----
    let help = format!("http://127.0.0.1:{port}/help");
    env.eval(&format!("window.rvCorePlugins.openWeb({help:?}, true);"));
    assert!(env.wait_for("!!document.querySelector('#web-view') && !document.querySelector('#web-view').hidden && document.querySelector('#workspace-view').hidden", 4000));
    assert!(env.wait_for(&format!("document.querySelector('#web-view .rvw-frame:not([hidden])').src === {help:?}"), 3000));
    assert_eq!(env.eval_str("return document.getElementById('rv-vh-title').textContent;"), format!("127.0.0.1:{port}"));
    env.eval(&format!(r#"const i = document.querySelector('#web-view .rvw-url'); i.value = 'localhost:{port}/help?x=1'; document.querySelector('#web-view .rvw-form').requestSubmit();"#));
    assert!(env.wait_for(&format!("document.querySelector('#web-view .rvw-frame:not([hidden])').src === 'http://localhost:{port}/help?x=1'"), 3000),
        "address bar: {}", env.eval_str("return JSON.stringify({ frames: [...document.querySelectorAll('#web-view .rvw-frame')].map(f => [f.src, f.hidden]), url: document.querySelector('#web-view .rvw-url').value, toast: (document.getElementById('rv-toast') || {}).textContent });"));
    env.eval(r#"document.querySelector('#web-view [data-w="back"]').click();"#);
    assert!(env.wait_for(&format!("document.querySelector('#web-view .rvw-frame:not([hidden])').src === {help:?}"), 3000));
    env.eval(r#"const i = document.querySelector('#web-view .rvw-url'); i.value = 'javascript:alert(1)'; document.querySelector('#web-view .rvw-form').requestSubmit();"#);
    env.sleep_ms(200);
    assert!(env.eval_bool(&format!("return document.querySelector('#web-view .rvw-frame:not([hidden])').src === {help:?};")));
    // Opening a note in the web tab turns it back into a note tab.
    env.eval("window.openFile('Welcome.md');");
    assert!(env.wait_for("document.querySelector('#web-view').hidden && !document.querySelector('#workspace-view').hidden && !document.querySelector('#web-view .rvw-frame')", 4000));
    // External links follow the setting.
    env.api("POST", "/api/file?path=Ext.md", &format!("# Ext\n[the help page]({help}#ext)\n"), &[]);
    env.eval("window.rvCorePlugins.setting('webOpenLinks', true); await window.loadFiles?.(); window.openFile('Ext.md');");
    env.eval(r#"document.querySelector('[data-view-mode="preview"]').click();"#);
    assert!(env.wait_for("!!document.querySelector('#preview-content a[href$=\"#ext\"]')", 5000));
    env.eval("document.querySelector('#preview-content a[href$=\"#ext\"]').click();");
    assert!(env.wait_for(&format!("!document.querySelector('#web-view').hidden && document.querySelector('#web-view .rvw-frame:not([hidden])').src === '{help}#ext'"), 4000));
    env.eval("window.openFile('Welcome.md');");
    env.eval(r#"document.querySelector('[data-view-mode="split"]').click();"#);

    // ---- Slides ----
    env.api("POST", "/api/file?path=Deck.md", "---\ntitle: Deck\n---\n# One\n\n---\n\n## Two\nSee [[Book A]]\n\n---\n\n## Three\n", &[]);
    let sl = env.api_json("GET", "/api/slides?path=Deck.md", "");
    assert_eq!(sl["slides"].as_array().unwrap().len(), 3);
    assert_eq!(env.api("GET", &format!("/api/slides?path={}", url_encode("../x.md")), "", &[]).0, 400);
    assert_eq!(env.api("GET", "/api/slides?path=Nope.md", "", &[]).0, 404);
    env.eval("await window.loadFiles?.(); window.openFile('Deck.md');");
    assert!(env.wait_for("document.getElementById('editor-textarea').value.includes('## Three')", 5000));
    assert!(env.eval_bool("return await window.rvCorePlugins.slides();"));
    assert!(env.wait_for("!!document.querySelector('#rv-slides .rv-slide h1') && document.querySelector('#rv-slides .rv-slides-count').textContent === '1 / 3'", 3000));
    let key = |k: &str| format!("document.dispatchEvent(new KeyboardEvent('keydown', {{ key: {k:?}, bubbles: true, cancelable: true }}));");
    env.eval(&key("ArrowRight"));
    assert!(env.wait_for("document.querySelector('#rv-slides .rv-slides-count').textContent === '2 / 3' && !!document.querySelector('#rv-slides .rv-slide .rv-ilink')", 3000));
    env.eval(&key("End"));
    assert!(env.wait_for("window.rvCorePlugins.slidesState().i === 2 && document.querySelector('#rv-slides .rv-slide h2').textContent === 'Three'", 3000));
    env.eval(&key("ArrowRight"));
    env.eval(&key("ArrowLeft"));
    assert!(env.wait_for("window.rvCorePlugins.slidesState().i === 1", 3000));
    env.eval(&key("Escape"));
    assert!(env.wait_for("!document.querySelector('#rv-slides')", 3000));

    // ---- Workspaces ----
    assert_eq!(env.api("POST", "/api/workspaces?name=Bad", "[1]", &[]).0, 400);
    assert_eq!(env.api("POST", "/api/workspaces?name=%20", "{}", &[]).0, 400);
    assert!(env.api("POST", "/api/workspaces?name=X", "{}", &[("Origin", "http://evil.example")]).0 >= 400);
    assert_eq!(env.api("POST", "/api/workspaces?name=Temp", "{\"tabs\":[]}", &[]).0, 200);
    assert_eq!(env.api("POST", "/api/workspaces/rename?old=Temp&new=Scratch", "", &[]).0, 200);
    assert_eq!(env.api("DELETE", "/api/workspaces?name=Scratch", "", &[]).0, 200);
    assert_eq!(env.api("DELETE", "/api/workspaces?name=Scratch", "", &[]).0, 400);
    // Start from a single tab.
    for _ in 0..8 {
        if !env.eval_bool("const x = document.querySelector('#tab-list .tab-close'); if (x) x.click(); return !!x;") { break; }
        env.sleep_ms(150);
    }
    assert_eq!(env.eval_str("return String(document.querySelectorAll('#tab-list > *').length);"), "1");
    env.eval("window.openFile('Book A.md');");
    assert!(env.wait_for("localStorage.getItem('rv-last-file') === 'Book A.md'", 4000));
    env.eval("document.getElementById('btn-new-tab').click(); window.openFile('Book B.md');");
    assert!(env.wait_for("localStorage.getItem('rv-last-file') === 'Book B.md'", 4000));
    assert!(env.eval_bool("return await window.rvCorePlugins.wsSave('Reading');"));
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(v.join(".rust-vault/workspaces.json")).unwrap()).unwrap();
    assert_eq!(saved["active"], "Reading");
    let tabs: Vec<&str> = saved["workspaces"]["Reading"]["tabs"].as_array().unwrap().iter().map(|t| t["file"].as_str().unwrap_or("")).collect();
    assert!(tabs.contains(&"Book A.md") && tabs.contains(&"Book B.md"), "{tabs:?}");
    // Change the layout, then load the workspace back.
    env.eval("window.openFile('Welcome.md');");
    env.sleep_ms(400);
    env.eval("setTimeout(() => window.rvCorePlugins.wsLoad('Reading'), 50);");
    env.sleep_ms(2500);
    assert!(env.wait_for("!!document.querySelector('#sidebar .sidebar-file') && document.querySelectorAll('#tab-list > *').length === 2", 8000), "tabs: {}", env.eval_str("return [...document.querySelectorAll('#tab-list > *')].map(x => x.textContent).join('|');"));
    let names = env.eval_str("return [...document.querySelectorAll('#tab-list > *')].map(x => x.textContent.trim()).join('|');");
    assert!(names.contains("Book A") && names.contains("Book B"), "{names}");
    assert!(env.wait_for("document.getElementById('rv-vh-title').textContent === 'Book B'", 4000));

    let errs = env.filtered_errors();
    assert!(errs.is_empty(), "view plugins errors: {errs:?}");
}
