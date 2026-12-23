mod common;

use common::{TestEnv, TestOpts};

// Ported from tests/web/file-menu.test.js
#[test]
fn file_menu_suite() {
    let mut env = TestEnv::start(TestOpts::default());
    let v = env.vault_dir.clone();

    let answer = |env: &mut TestEnv, val: &str| {
        env.eval(&format!(r#"
            const i = document.querySelector('.rv-modal-body input');
            i.value = {val_json};
            i.dispatchEvent(new KeyboardEvent('keydown', {{ key: 'Enter', bubbles: true }}));
        "#, val_json = serde_json::to_string(val).unwrap()));
        env.sleep_ms(200);
    };
    let rclick = |env: &mut TestEnv, sel: &str| -> Vec<String> {
        env.eval(&format!(r#"
            document.querySelector({s}).dispatchEvent(new MouseEvent('contextmenu', {{ bubbles: true, cancelable: true, clientX: 50, clientY: 50 }}));
        "#, s = serde_json::to_string(sel).unwrap()));
        env.sleep_ms(80);
        let arr = env.eval(r#"return [...document.querySelectorAll('.rv-ctx .rv-menu-item')].map(b => b.children[1].textContent);"#);
        arr.as_array().unwrap().iter().filter_map(|x| x.as_str().map(String::from)).collect()
    };
    let choose = |env: &mut TestEnv, label: &str| {
        env.eval(&format!(r#"
            [...document.querySelectorAll('.rv-ctx .rv-menu-item')].find(b => b.children[1].textContent === {l}).click();
        "#, l = serde_json::to_string(label).unwrap()));
        env.sleep_ms(120);
    };

    // Embeds in Live Preview (wait for async embed fetches to populate table, list, and canvas card)
    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="Links.md"]').click();"#);
    assert!(env.wait_for(r#"(() => {
        const slots = [...document.querySelectorAll('#rv-cm-mount .rvb-embed-slot')];
        return slots.length === 2 && !!slots[0].querySelector('.rvb-table') &&
               !!slots[1].querySelector('.rvb-list') && slots[1].querySelectorAll('.rvb-list li').length === 1 &&
               !!document.querySelector('#rv-cm-mount .rv-canvas-embed');
    })()"#, 10000));

    // Clicking a header in embedded base opens menu without revealing source
    env.eval(r#"
        const th = document.querySelector('#rv-cm-mount .rvb-embed-slot th[data-col]');
        if (th) { th.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true })); th.click(); }
    "#);
    env.sleep_ms(200);
    assert!(env.eval_bool("return !!document.querySelector('.rvb-pop') && document.querySelectorAll('#rv-cm-mount .rvb-embed-slot').length === 2;"));
    env.eval("document.body.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));");

    // Explorer context menu on a base
    let items = rclick(&mut env, r#"#sidebar .sidebar-file[data-file="Books.base"]"#);
    for want in ["Open in new tab", "Open to the right", "Make a copy", "Move file to...", "Bookmark...", "Copy link", "Copy path", "Rename...", "Delete"] {
        assert!(items.iter().any(|x| x == want), "missing menu item {want} in {items:?}");
    }
    choose(&mut env, "Rename...");
    answer(&mut env, "Library");
    env.sleep_ms(1200);
    assert!(v.join("Library.base").exists() && !v.join("Books.base").exists());
    let links = std::fs::read_to_string(v.join("Links.md")).unwrap();
    assert!(links.contains("![[Library.base]]") && links.contains("![[Library.base#Short]]") && !links.contains("Books.base"));
    assert!(env.eval_bool(r#"return /Library\.base/.test(document.querySelector('#editor-textarea').value);"#));
    assert!(env.eval_bool(r#"return !!document.querySelector('#sidebar .sidebar-file[data-file="Library.base"]');"#));

    // Move canvas into projects/
    rclick(&mut env, r#"#sidebar .sidebar-file[data-file="Board.canvas"]"#);
    choose(&mut env, "Move file to...");
    env.eval(r#"
        const opt = [...document.querySelectorAll('.rv-modal-body button, .rv-modal-body [data-value], .rv-modal-body li')].find(b => b.textContent.trim() === 'projects');
        if (opt) opt.click();
    "#);
    env.sleep_ms(1200);
    assert!(v.join("projects/Board.canvas").exists());
    assert!(std::fs::read_to_string(v.join("Links.md")).unwrap().contains("[[Board.canvas|the board]]"));

    // Make a copy
    rclick(&mut env, r#"#sidebar .sidebar-file[data-file="Library.base"]"#);
    choose(&mut env, "Make a copy");
    env.sleep_ms(1000);
    assert!(v.join("Library 1.base").exists() && std::fs::read_to_string(v.join("Library 1.base")).unwrap().contains("name: Short"));

    // Open to the right then delete
    rclick(&mut env, r#"#sidebar .sidebar-file[data-file="Library 1.base"]"#);
    choose(&mut env, "Open to the right");
    assert!(env.wait_for("!!document.querySelector('#rv-b-body .rvb-table') && /Library 1/.test(document.querySelector('#rv-b-tabs .rv-b-tab.active').textContent)", 6000));
    rclick(&mut env, r#"#sidebar .sidebar-file[data-file="Library 1.base"]"#);
    choose(&mut env, "Delete");
    env.sleep_ms(200);
    env.eval(r#"const c = [...document.querySelectorAll('button')].find(b => /^Delete$/.test(b.textContent.trim()) && b.closest('.fixed')); if (c) c.click();"#);
    env.sleep_ms(1200);
    assert!(!v.join("Library 1.base").exists() && v.join(".trash/Library 1.base").exists());
    assert!(env.eval_bool("return !document.querySelector('#rv-b-body .rvb-table') && /New tab/.test(document.querySelector('#rv-b-tabs .rv-b-tab.active').textContent);"));

    // Open in new tab
    let n0 = env.eval("return document.querySelectorAll('#tab-list>div').length;").as_u64().unwrap();
    rclick(&mut env, r#"#sidebar .sidebar-file[data-file="Ideas.md"]"#);
    choose(&mut env, "Open in new tab");
    assert!(env.wait_for(&format!("document.querySelectorAll('#tab-list>div').length === {} && /Ideas/.test(document.querySelector('#editor-textarea').value||'')", n0 + 1), 6000));

    // Folder menu -> New base
    let fitems = rclick(&mut env, r#"[data-folder="projects"]"#);
    for want in ["New note", "New canvas", "New base", "Copy path"] {
        assert!(fitems.iter().any(|x| x == want));
    }
    choose(&mut env, "New base");
    answer(&mut env, "Projects DB");
    env.sleep_ms(1200);
    assert!(v.join("projects/Projects DB.base").exists());
    assert!(std::fs::read_to_string(v.join("projects/Projects DB.base")).unwrap().contains(r#"inFolder("projects")"#));

    // Go to file finds canvas & base
    env.eval(r#"document.querySelector('#open-quick-switcher').click();"#);
    env.sleep_ms(100);
    env.eval(r#"const qi = document.querySelector('#qs-input'); qi.value = 'board'; qi.dispatchEvent(new Event('input', { bubbles: true }));"#);
    env.sleep_ms(200);
    assert!(env.eval_bool(r#"return [...document.querySelectorAll('[data-qs]')].some(b => b.dataset.qs === 'projects/Board.canvas');"#));
    env.eval(r#"const qi = document.querySelector('#qs-input'); qi.value = 'projects db'; qi.dispatchEvent(new Event('input', { bubbles: true }));"#);
    env.sleep_ms(200);
    env.eval(r#"document.querySelector('[data-qs="projects/Projects DB.base"]').click();"#);
    assert!(env.wait_for("!document.querySelector('#base-view').hidden", 5000));

    let errs = env.filtered_errors();
    assert!(errs.is_empty(), "file_menu errors: {errs:?}");
}

// Ported from tests/web/folders.test.js
#[test]
fn folders_suite() {
    let mut env = TestEnv::start(TestOpts::default());
    let v = env.vault_dir.clone();

    let answer = |env: &mut TestEnv, val: &str| {
        env.eval(&format!(r#"
            const i = document.querySelector('.rv-modal-body input');
            i.value = {val_json};
            i.dispatchEvent(new KeyboardEvent('keydown', {{ key: 'Enter', bubbles: true }}));
        "#, val_json = serde_json::to_string(val).unwrap()));
        env.sleep_ms(250);
    };
    let rclick = |env: &mut TestEnv, sel: &str| -> Vec<String> {
        env.eval(&format!(r#"
            document.querySelector({s}).dispatchEvent(new MouseEvent('contextmenu', {{ bubbles: true, cancelable: true, clientX: 40, clientY: 40 }}));
        "#, s = serde_json::to_string(sel).unwrap()));
        env.sleep_ms(80);
        env.eval(r#"return [...document.querySelectorAll('.rv-ctx .rv-menu-item')].map(b => b.children[1].textContent);"#)
            .as_array().unwrap().iter().filter_map(|x| x.as_str().map(String::from)).collect()
    };
    let choose = |env: &mut TestEnv, label: &str| {
        env.eval(&format!(r#"[...document.querySelectorAll('.rv-ctx .rv-menu-item')].find(b => b.children[1].textContent === {l}).click();"#, l = serde_json::to_string(label).unwrap()));
        env.sleep_ms(120);
    };
    let drag = |env: &mut TestEnv, src: &str, dst: &str| -> (bool, String) {
        let res = env.eval(&format!(r#"
            const data = {{}};
            const x = {{ data, effectAllowed: '', dropEffect: '', setData(k, v) {{ data[k] = v; }}, getData(k) {{ return data[k] || ''; }}, types: [] }};
            const fire = (el, type) => {{ const e = new Event(type, {{ bubbles: true, cancelable: true }}); Object.defineProperty(e, 'dataTransfer', {{ value: x }}); el.dispatchEvent(e); return e; }};
            const s = document.querySelector({src}), d = document.querySelector({dst});
            fire(s, 'dragstart');
            const ov = fire(d, 'dragover');
            fire(d, 'drop');
            fire(s, 'dragend');
            return {{ accepted: ov.defaultPrevented, plain: data['text/plain'] || '' }};
        "#, src = serde_json::to_string(src).unwrap(), dst = serde_json::to_string(dst).unwrap()));
        env.sleep_ms(1400);
        (res["accepted"].as_bool().unwrap_or(false), res["plain"].as_str().unwrap_or("").to_string())
    };

    // Empty folder visible with count 0
    assert!(env.eval_bool(r#"
        const es = document.querySelector('#sidebar [data-folder="projects/empty-sub"]');
        return !!es && es.lastElementChild.textContent === '0' &&
               ![...document.querySelectorAll('#sidebar .sidebar-file')].some(b => /rvdir/.test(b.dataset.file));
    "#));

    // New folder
    env.eval(r#"document.querySelectorAll('button[title="New folder"]')[0].click();"#);
    env.sleep_ms(100);
    answer(&mut env, "Areas");
    env.sleep_ms(700);
    assert!(v.join("Areas").is_dir() && std::fs::read_dir(v.join("Areas")).unwrap().count() == 0);

    // Rename folder while note inside is open
    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="projects/Learning Rust.md"]').click();"#);
    env.sleep_ms(1200);
    rclick(&mut env, r#"#sidebar [data-folder="projects"]"#);
    choose(&mut env, "Rename...");
    answer(&mut env, "Work");
    env.sleep_ms(1600);
    assert!(v.join("Work/Learning Rust.md").exists() && !v.join("projects").exists());
    assert!(env.eval_bool(r#"return /# Learning Rust/.test(document.querySelector('#editor-textarea').value) && !!document.querySelector('#sidebar [data-folder="Work/empty-sub"]');"#));

    // Drag folder into folder & reject dragging into own child
    let (acc, _) = drag(&mut env, r#"#sidebar [data-folder="Work"]"#, r#"#sidebar [data-folder="Areas"]"#);
    assert!(acc && v.join("Areas/Work/Learning Rust.md").exists());
    let (acc, _) = drag(&mut env, r#"#sidebar [data-folder="Areas"]"#, r#"#sidebar [data-folder="Areas/Work"]"#);
    assert!(!acc && v.join("Areas/Work").exists());

    // Drag file into folder & back to root
    let (acc, plain) = drag(&mut env, r#"#sidebar .sidebar-file[data-file="Ideas.md"]"#, r#"#sidebar [data-folder="Areas"]"#);
    assert!(acc && v.join("Areas/Ideas.md").exists() && plain == "[[Ideas]]");
    let (acc, _) = drag(&mut env, r#"#sidebar .sidebar-file[data-file="Areas/Ideas.md"]"#, "#sidebar");
    assert!(acc && v.join("Ideas.md").exists());
    let (acc, _) = drag(&mut env, r#"#sidebar .sidebar-file[data-file="Ideas.md"]"#, "#sidebar");
    assert!(!acc);

    // Canvas drag payload
    let (_, cplain) = drag(&mut env, r#"#sidebar .sidebar-file[data-file="Board.canvas"]"#, "#sidebar");
    assert_eq!(cplain, "![[Board.canvas]]");

    // Delete folder
    rclick(&mut env, r#"#sidebar [data-folder="Areas"]"#);
    choose(&mut env, "Delete");
    env.sleep_ms(150);
    env.eval(r#"const c = [...document.querySelectorAll('button')].find(b => /^Delete$/.test(b.textContent.trim()) && b.closest('.fixed')); if (c) c.click();"#);
    env.sleep_ms(1400);
    assert!(!v.join("Areas").exists() && v.join(".trash/Areas/Work/Learning Rust.md").exists());

    // Blank-space menu
    let bl = rclick(&mut env, "#sidebar");
    assert_eq!(bl, vec!["New note", "New folder"]);
    env.eval("document.body.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));");

    // New tab ... menu -> Split down
    env.eval(r#"document.querySelector('#btn-new-tab').click();"#);
    env.sleep_ms(300);
    env.eval(r#"document.querySelector('#rv-view-header button[title="More options"]').click();"#);
    env.sleep_ms(80);
    let nt = env.eval_str(r#"return [...document.querySelectorAll('#rv-vh-menu > .rv-menu-item')].map(b => b.children[1].textContent).join('|');"#);
    assert_eq!(nt, "Split right|Split down");
    env.eval(r#"document.querySelectorAll('#rv-vh-menu > .rv-menu-item')[1].click();"#);
    env.sleep_ms(500);
    assert!(env.eval_bool("return document.querySelector('#rv-center').classList.contains('rv-split-down');"));

    let errs = env.filtered_errors();
    assert!(errs.is_empty(), "folders errors: {errs:?}");
}

// Ported from tests/web/tab-drag.test.js
#[test]
fn tab_drag_and_slash_commands() {
    let mut env = TestEnv::start(TestOpts {
        preload_js: r#"localStorage.setItem('rv-settings', JSON.stringify({ plugins: { 'slash-commands': true } }));"#,
        ..Default::default()
    });
    let v = env.vault_dir.clone();

    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="Welcome.md"]').click();"#);
    env.sleep_ms(800);
    for f in ["Ideas.md", "Workflow.md"] {
        env.eval(&format!(r#"document.querySelector('#btn-new-tab').click();"#));
        env.sleep_ms(180);
        env.eval(&format!(r#"document.querySelector('#sidebar .sidebar-file[data-file="{f}"]').click();"#));
        env.sleep_ms(800);
    }

    let drag_js = |src_expr: &str, dst_expr: &str, cx: i32| {
        format!(r#"
            const layout = list => [...list.children].forEach((el, i) => {{ el.getBoundingClientRect = () => ({{ left: i*100, right: i*100+100, width: 100, top: 0, bottom: 30, height: 30 }}); }});
            layout(document.querySelector('#tab-list'));
            layout(document.querySelector('#rv-b-tabs'));
            const data = {{}};
            const x = {{ data, effectAllowed: '', dropEffect: '', setData(k,v){{data[k]=v;}}, getData(k){{return data[k]||'';}}, types: [] }};
            const src = ({src_expr}), dst = ({dst_expr});
            const mk = (t) => {{ const e = new MouseEvent(t, {{ bubbles: true, cancelable: true, clientX: {cx} }}); Object.defineProperty(e, 'dataTransfer', {{ value: x }}); return e; }};
            src.dispatchEvent(mk('dragstart'));
            const ov = mk('dragover'); dst.dispatchEvent(ov);
            dst.dispatchEvent(mk('drop'));
            src.dispatchEvent(mk('dragend'));
            return {{ accepted: ov.defaultPrevented, plain: data['text/plain'] || '' }};
        "#)
    };

    // Reorder Workflow before Welcome
    let r = env.eval(&drag_js(
        "[...document.querySelector('#tab-list').children].find(el => /Workflow/.test(el.textContent))",
        "[...document.querySelector('#tab-list').children].find(el => /Welcome/.test(el.textContent))",
        10,
    ));
    env.sleep_ms(900);
    assert!(r["accepted"].as_bool().unwrap_or(false));
    assert_eq!(r["plain"].as_str(), Some("[[Workflow]]"));
    assert!(env.eval_bool(r#"
        const ts = [...document.querySelectorAll('#tab-list > div')].map(el => el.querySelector('.truncate').textContent);
        return ts.findIndex(t => t.startsWith('Workflow')) < ts.findIndex(t => t.startsWith('Welcome'));
    "#));

    // Move Ideas to right pane
    env.eval(&drag_js(
        "[...document.querySelector('#tab-list').children].find(el => /Ideas/.test(el.textContent))",
        "document.querySelector('#rv-b-tabs').children[0]",
        10,
    ));
    env.sleep_ms(900);
    assert!(env.eval_bool(r#"return /Ideas/.test(document.querySelector('#rv-b-tabs .rv-b-tab.active').textContent);"#));

    // And back to left pane
    env.eval(&drag_js(
        "document.querySelector('#rv-b-tabs').children[0]",
        "document.querySelector('#tab-list').children[0]",
        10000,
    ));
    env.sleep_ms(900);
    assert!(env.eval_bool(r#"return /Ideas/.test(document.querySelector('#editor-textarea').value);"#));

    // Graph tab stays in right pane
    env.eval(&drag_js(
        "[...document.querySelector('#rv-b-tabs').children].find(el => /hub/.test(el.textContent))",
        "document.querySelector('#tab-list').children[0]",
        10,
    ));
    env.sleep_ms(500);
    assert!(env.eval_bool(r#"return [...document.querySelector('#rv-b-tabs').children].some(el => /hub/.test(el.textContent));"#));

    // Explorer file onto right pane tab bar
    env.eval(&drag_js(
        r#"document.querySelector('#sidebar .sidebar-file[data-file="Reading List.md"]')"#,
        "document.querySelector('#rv-b-tabs').children[0]",
        10,
    ));
    env.sleep_ms(900);
    assert!(v.join("Reading List.md").exists());
    assert!(env.eval_bool(r#"return /Reading List/.test(document.querySelector('#rv-b-tabs .rv-b-tab.active').textContent);"#));

    // Slash commands powered by rv-live.wasm inside real CodeMirror 6 in Chrome!
    let slash_ok = env.eval_bool(r#"
        const c = document.querySelector('#rv-cm-mount .cm-content');
        const view = c && c.cmTile && c.cmTile.root && c.cmTile.root.view;
        if (!view) return false;
        const end = view.state.doc.length;
        view.dispatch({ changes: { from: end, insert: '\n/tog' }, selection: { anchor: end + 5 }, userEvent: 'input.type' });
        return true;
    "#);
    assert!(slash_ok, "CodeMirror view must be reachable");
    assert!(env.wait_for("[...document.querySelectorAll('.cm-tooltip-autocomplete li')].some(li => /Toggle bold/.test(li.textContent))", 4000), "typing /tog should open slash commands via rv-live.wasm");
    assert!(env.eval_bool(r#"return [...document.querySelectorAll('.cm-tooltip-autocomplete li')].some(li => /Toggle bold.*⌘B/.test(li.textContent));"#));
    env.eval(r#"
        const li = [...document.querySelectorAll('.cm-tooltip-autocomplete li')].find(li => /^Toggle highlight/.test(li.textContent));
        li.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true }));
        li.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    "#);
    env.sleep_ms(400);
    assert!(env.eval_bool(r#"
        const c = document.querySelector('#rv-cm-mount .cm-content');
        const txt = c.cmTile.root.view.state.doc.toString();
        return !/\/tog/.test(txt) && (/====\s*$/.test(txt) || /==\s*==/.test(txt));
    "#));

    let errs = env.filtered_errors();
    assert!(errs.is_empty(), "tab_drag errors: {errs:?}");
}

// Ported from tests/web/view-menu.test.js (incl. popout mode)
#[test]
fn view_menu_and_popout() {
    let mut env = TestEnv::start(TestOpts::default());
    let v = env.vault_dir.clone();
    let base_url = format!("http://127.0.0.1:{}", env.port);

    let open_menu = |env: &mut TestEnv| -> Vec<String> {
        env.eval(r#"
            document.body.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
            document.querySelector('#rv-view-header button[title="More options"]').click();
        "#);
        env.sleep_ms(90);
        env.eval(r#"return [...document.querySelectorAll('#rv-vh-menu > .rv-menu-item')].map(b => b.children[1].textContent);"#)
            .as_array().unwrap().iter().filter_map(|x| x.as_str().map(String::from)).collect()
    };
    let pick = |env: &mut TestEnv, label: &str| {
        env.eval(&format!(r#"
            const b = [...document.querySelectorAll('#rv-vh-menu > .rv-menu-item, .rv-submenu .rv-menu-item')].find(b => b.children[1].textContent === {l});
            if (!b) return;
            if (b.querySelector('.rv-menu-chev') && b.querySelector('.rv-menu-chev').textContent === 'chevron_right') b.dispatchEvent(new MouseEvent('mouseenter'));
            else b.click();
        "#, l = serde_json::to_string(label).unwrap()));
        env.sleep_ms(160);
    };

    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="projects/Learning Rust.md"]').click();"#);
    env.sleep_ms(1400);

    let labels = open_menu(&mut env);
    for item in ["Backlinks in document", "Reading view", "Source mode", "Split right", "Split down", "Open in new window", "Rename...", "Move file to...", "Bookmark...", "Add file property", "Find...", "Replace...", "Copy path", "Open linked view", "Delete file"] {
        assert!(labels.iter().any(|x| x == item), "missing {item} in {labels:?}");
    }

    pick(&mut env, "Backlinks in document");
    let labels = open_menu(&mut env);
    assert!(labels.contains(&"Backlinks in document".to_string()));
    pick(&mut env, "Reading view");
    env.sleep_ms(250);
    assert!(env.eval_bool(r#"return !!document.querySelector('.view-mode-btn[aria-pressed="true"][data-view-mode="preview"]');"#));
    open_menu(&mut env); pick(&mut env, "Editing view");
    open_menu(&mut env); pick(&mut env, "Source mode");
    assert!(env.eval_bool("return !document.querySelector('#rv-cm-mount .cm-rv-live') && !!document.querySelector('#rv-cm-mount .cm-rv');"));
    open_menu(&mut env); pick(&mut env, "Live Preview");
    assert!(env.eval_bool("return !!document.querySelector('#rv-cm-mount .cm-rv-live');"));

    // Find / Replace
    open_menu(&mut env); pick(&mut env, "Find...");
    assert!(env.eval_bool("return !!document.querySelector('#rv-cm-mount .cm-search') && document.activeElement.name === 'search';"));
    open_menu(&mut env); pick(&mut env, "Replace...");
    assert!(env.eval_bool("return document.activeElement.name === 'replace';"));

    // Add file property
    open_menu(&mut env); pick(&mut env, "Add file property");
    env.eval(r#"const i = document.querySelector('.rv-modal-body input'); i.value = 'rating'; i.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));"#);
    env.sleep_ms(800);
    assert!(std::fs::read_to_string(v.join("projects/Learning Rust.md")).unwrap().contains("\nrating:\n"));

    // Copy path submenu
    open_menu(&mut env); pick(&mut env, "Copy path");
    pick(&mut env, "Copy Rust Vault URL");
    assert_eq!(env.eval_str("return window.__clip.slice(-1)[0] || '';"), format!("{base_url}/#open=projects%2FLearning%20Rust.md"));

    // Open in new window
    open_menu(&mut env); pick(&mut env, "Open in new window");
    assert!(env.eval_str("return window.__opened[0] || '';").ends_with("#open=projects%2FLearning%20Rust.md&popout=1"));

    // Split down / back to right
    open_menu(&mut env); pick(&mut env, "Split down");
    env.sleep_ms(900);
    assert!(env.eval_bool("return document.querySelector('#rv-center').classList.contains('rv-split-down') && !document.querySelector('#rv-pane-b').hidden;"));
    env.eval(r#"document.querySelector('#rv-b-actions button[title="More options"]').click();"#);
    env.sleep_ms(80);
    pick(&mut env, "Split right");
    env.sleep_ms(500);
    assert!(env.eval_bool("return !document.querySelector('#rv-center').classList.contains('rv-split-down');"));

    // Delete file
    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="Ideas.md"]').click();"#);
    env.sleep_ms(1200);
    open_menu(&mut env); pick(&mut env, "Delete file");
    env.sleep_ms(200);
    env.eval(r#"const c = [...document.querySelectorAll('button')].find(b => /^Delete$/.test(b.textContent.trim()) && b.closest('.fixed')); if (c) c.click();"#);
    env.sleep_ms(1000);
    assert!(!v.join("Ideas.md").exists() && v.join(".trash/Ideas.md").exists());

    // Pop-out URL mode (fresh document load via about:blank; popout hides sidebar so wait for rv-popout directly)
    let popout_url = format!("http://127.0.0.1:{}/#open=projects%2FLearning%20Rust.md&popout=1", env.port);
    env.cdp.call("Page.navigate", serde_json::json!({ "url": "about:blank" })).unwrap();
    env.sleep_ms(100);
    env.cdp.call("Page.navigate", serde_json::json!({ "url": popout_url })).unwrap();
    env.sleep_ms(300);
    assert!(env.wait_for("!!document.documentElement && document.documentElement.classList.contains('rv-popout') && /# Learning Rust/.test((document.querySelector('#editor-textarea')||{}).value||'')", 8000));
    assert_eq!(env.eval_str("return location.hash;"), "");

    let errs = env.filtered_errors();
    assert!(errs.is_empty(), "view_menu errors: {errs:?}");
}
