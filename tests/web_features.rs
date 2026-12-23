mod common;

use std::process::Command;

use common::{url_encode, TestEnv, TestOpts};

// Ported from tests/web/graph-inspector.test.js
#[test]
fn graph_inspector_suite() {
    let mut env = TestEnv::start(TestOpts::default());
    env.eval("window.rvOpenGraph();");
    assert!(env.wait_for("!document.querySelector('#graph-view').hidden && /\\d+ nodes/.test(document.querySelector('#graph-info').textContent)", 8000));
    let n0 = env.filtered_errors().len();
    // Clicking Open with nothing selected must do nothing without error.
    env.eval("document.querySelector('#insp-open').click();");
    env.sleep_ms(200);
    assert_eq!(env.filtered_errors().len(), n0, "Open with nothing selected must not error");
    // Verify graph canvas actually rendered nodes with real geometry in headless Chrome.
    assert!(env.eval_bool(r#"
        const c = document.querySelector('#graph-canvas');
        return !!c && c.width > 0 && c.height > 0 && document.querySelector('#stats-panel').innerHTML.length > 100;
    "#));
}

// Ported from tests/web/vaults-help-graph.test.js
#[test]
fn vaults_help_graph_suite() {
    let mut env = TestEnv::start(TestOpts::default());
    let other = env.other_dir.clone();
    let tmp = env.tmp_dir.clone();

    let answer = |env: &mut TestEnv, val: &str| {
        env.eval(&format!(r#"
            const i = document.querySelector('.rv-modal-body input');
            i.value = {val_json};
            i.dispatchEvent(new KeyboardEvent('keydown', {{ key: 'Enter', bubbles: true }}));
        "#, val_json = serde_json::to_string(val).unwrap()));
        env.sleep_ms(250);
    };

    // Graph opened directly loads its data
    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="Welcome.md"]').click();"#);
    env.sleep_ms(700);
    let n0 = env.filtered_errors().len();
    env.eval(r#"
        window.switchDesktopView('graph');
        window.dispatchEvent(new Event('resize'));
        document.querySelector('#rv-st-top .rv-ib').click();
    "#);
    assert!(env.wait_for(r#"/\d+ nodes/.test(document.querySelector('#graph-info').textContent) && !document.querySelector('#graph-info').textContent.startsWith('0 ')"#, 6000));
    assert_eq!(env.filtered_errors().len(), n0);

    env.eval("window.switchDesktopView('workspace');");
    assert!(env.eval_bool(r#"return /closeQS\(\);rvOpenGraph\(\)/.test(document.documentElement.innerHTML) && !/switchDesktopView\('graph'\);closeQS/.test(document.documentElement.innerHTML);"#));
    env.eval("window.rvOpenGraph();");
    assert!(env.wait_for("!document.querySelector('#graph-view').hidden && document.querySelector('#stats-panel').innerHTML.length > 100", 5000));
    env.eval("window.switchDesktopView('workspace');");

    // Logo, icon font, favicon, help page
    assert!(env.eval_bool(r#"
        return !!document.querySelector('#rv-st-badge svg.rv-logo') &&
               !!document.querySelector('#vault-switcher-btn svg.rv-logo') &&
               !!document.querySelector('#about-modal svg.rv-logo-about') &&
               !!document.querySelector('#vault-manager-modal .rv-logo-box svg.rv-logo') &&
               !document.querySelector('link[href*="Material+Symbols"]');
    "#));
    let (_, fav) = env.api("GET", "/favicon.ico", "", &[]);
    assert!(fav.contains(r#"<mask id="rvlm""#) && fav.contains("#DE9488"));
    let (st, help) = env.api("GET", "/help", "", &[]);
    assert_eq!(st, 200);
    assert!(help.contains("<title>Rust Vault Help</title>") && help.contains(r#"class="rv-logo""#) && help.contains(r#"id="keys""#) && !help.contains("__LOGO__"));

    // Help buttons
    env.eval("document.querySelector('#rv-help-docs').click();");
    env.eval("document.querySelector('#rv-help-github').click(); document.querySelector('#rv-help-community').click();");
    env.sleep_ms(100);
    assert!(env.eval_bool(r#"return window.__opened.includes('/help') && window.__opened.some(u => /github\.com\/[^/]+\/rust-vault$/.test(u)) && window.__opened.some(u => /^https:\/\/discord\.gg\/\w+$/.test(u));"#));

    // Open folder as vault (refuse /, accept otherv)
    env.eval("document.querySelector('#vault-switcher-btn').click();");
    env.sleep_ms(120);
    env.eval(r#"[...document.querySelectorAll('#rv-vh-menu .rv-menu-item')].find(b => /Manage vaults/.test(b.textContent)).click();"#);
    env.sleep_ms(150);
    env.eval("document.querySelector('#rv-vault-open').click();");
    env.sleep_ms(150);
    answer(&mut env, "/");
    env.sleep_ms(500);
    assert_eq!(env.api_json("GET", "/api/vault-info", "")["name"].as_str(), Some("vtest"));

    env.eval("document.querySelector('#rv-vault-open').click();");
    env.sleep_ms(150);
    answer(&mut env, other.to_str().unwrap());
    env.sleep_ms(900);
    let info = env.api_json("GET", "/api/vault-info", "");
    assert_eq!(info["path"].as_str(), Some(other.to_str().unwrap()));
    assert!(other.join(".rust-vault").exists());

    // Create new vault (refuse traversal, accept valid name)
    env.eval("document.querySelector('#vault-switcher-btn').click();");
    env.sleep_ms(120);
    env.eval(r#"[...document.querySelectorAll('#rv-vh-menu .rv-menu-item')].find(b => /Manage vaults/.test(b.textContent)).click();"#);
    env.sleep_ms(150);
    env.eval("document.querySelector('#rv-vault-create').click();");
    env.sleep_ms(150);
    answer(&mut env, "../evil");
    answer(&mut env, tmp.to_str().unwrap());
    env.sleep_ms(500);
    assert_eq!(env.api_json("GET", "/api/vault-info", "")["path"].as_str(), Some(other.to_str().unwrap()));

    env.eval("document.querySelector('#rv-vault-create').click();");
    env.sleep_ms(150);
    answer(&mut env, "New Vault");
    answer(&mut env, tmp.to_str().unwrap());
    env.sleep_ms(900);
    assert_eq!(env.api_json("GET", "/api/vault-info", "")["name"].as_str(), Some("New Vault"));
    assert!(tmp.join("New Vault/.rust-vault").exists());

    // Sign in -> Sync view
    env.eval("document.querySelector('#rv-vault-sync').click();");
    env.sleep_ms(200);
    assert!(env.eval_bool("return !document.querySelector('#sync-view').hidden;"));
    env.api("POST", "/api/switch-vault?to=main", "", &[]);

    let errs = env.filtered_errors();
    assert!(errs.is_empty(), "vaults_help_graph errors: {errs:?}");
}

// Ported from tests/web/stitch-and-sandbox.test.js (both phases!)
#[test]
fn stitch_and_sandbox_suite() {
    let mut env = TestEnv::start(TestOpts::default());

    assert!(env.eval_bool(r#"
        const root = document.documentElement;
        return root.classList.contains('rv-st') &&
               /@font-face\{font-family:"Space Grotesk"[^}]*\/assets\/fonts\/space-grotesk\.woff2/.test((document.querySelector('#rv-font-faces')||{}).textContent||'') &&
               !document.querySelector('link[href*="family=Newsreader"]') &&
               !document.querySelector('#rv-font-google') &&
               !!document.querySelector('#rv-st-top') &&
               document.querySelector('#rv-st-vault').textContent === 'vtest' &&
               [...document.querySelectorAll('.rv-left [data-left-tab] .rv-tab-label')].map(x => x.textContent).join('/') === 'Files/Search/Saved' &&
               document.querySelector('#rv-right-title').textContent === 'Backlinks' &&
               document.querySelector('#rv-st-ready-text').textContent === 'Local vault ready' &&
               document.querySelector('#rv-sync-btn').classList.contains('warn');
    "#));

    // Theme toggle
    env.eval("document.querySelector('#rv-st-theme').click();");
    env.sleep_ms(100);
    env.eval("document.querySelector('#rv-st-theme').click();");
    env.sleep_ms(100);

    // Inspector title follows Outline
    env.eval(r#"document.querySelector('#rv-right-tabs [data-right-panel="outline"]').click();"#);
    env.sleep_ms(200);
    assert_eq!(env.eval_str("return document.querySelector('#rv-right-title').textContent;"), "Outline");

    // Stacked tabs
    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="Welcome.md"]').click();"#);
    env.sleep_ms(700);
    for f in ["Ideas.md", "Workflow.md"] {
        env.eval("document.querySelector('#btn-new-tab').click();");
        env.sleep_ms(160);
        env.eval(&format!(r#"document.querySelector('#sidebar .sidebar-file[data-file="{f}"]').click();"#));
        env.sleep_ms(700);
    }
    env.eval(r#"[...document.querySelectorAll('#tab-bar .rv-ib')].find(b => b.title === 'Show open tabs').click();"#);
    env.sleep_ms(100);
    env.eval(r#"[...document.querySelectorAll('#rv-tab-menu .rv-menu-item')].find(b => /Stack tabs/.test(b.textContent)).click();"#);
    env.sleep_ms(200);
    assert_eq!(env.eval("return document.querySelectorAll('#rv-spines .rv-spine').length;").as_u64(), Some(2));
    env.eval(r#"[...document.querySelectorAll('#rv-spines .rv-spine')].find(s => /Welcome/.test(s.title)).click();"#);
    env.sleep_ms(600);
    assert!(env.eval_bool(r#"return /Welcome/.test(document.querySelector('#tab-list > div.bg-light-surface-container-lowest').textContent);"#));
    env.eval("document.querySelectorAll('#rv-spines .rv-spine')[0].querySelector('.rv-spine-x').click();");
    env.sleep_ms(400);
    assert_eq!(env.eval("return document.querySelectorAll('#rv-spines .rv-spine').length;").as_u64(), Some(1));
    env.eval(r#"[...document.querySelectorAll('#tab-bar .rv-ib')].find(b => b.title === 'Show open tabs').click();"#);
    env.sleep_ms(100);
    env.eval(r#"[...document.querySelectorAll('#rv-tab-menu .rv-menu-item')].find(b => /Stack tabs/.test(b.textContent)).click();"#);
    env.sleep_ms(200);
    assert!(env.eval_bool("return !document.querySelector('#rv-spines');"));

    // Settings: Classic style + font sources
    env.eval(r#"[...document.querySelectorAll('.rv-vault-bar .rv-ib')].find(b => b.title === 'Settings').click();"#);
    env.sleep_ms(300);
    env.eval(r#"
        const nav = [...document.querySelectorAll('#rv-settings *, .rvs-nav *')].find(el => el.textContent.trim() === 'Appearance' && el.children.length < 3);
        if (nav) nav.click();
    "#);
    env.sleep_ms(250);
    assert!(env.eval_bool(r#"
        const selFor = v => [...document.querySelectorAll('select')].find(s => [...s.options].some(o => o.value === v));
        const st = selFor('classic'), fs = selFor('google');
        if (!st || !fs) return false;
        st.value = 'classic'; st.dispatchEvent(new Event('change', { bubbles: true }));
        const classicOff = !document.documentElement.classList.contains('rv-st');
        st.value = 'stitch'; st.dispatchEvent(new Event('change', { bubbles: true }));
        fs.value = 'system'; fs.dispatchEvent(new Event('change', { bubbles: true }));
        const sysOk = document.documentElement.dataset.rvFonts === 'system' && document.querySelector('#rv-font-faces').textContent === '';
        fs.value = 'bundled'; fs.dispatchEvent(new Event('change', { bubbles: true }));
        return classicOff && sysOk && /@font-face/.test(document.querySelector('#rv-font-faces').textContent);
    "#));
    env.eval("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));");
    env.sleep_ms(150);

    // Switch to sandbox vault and test sandbox phase! Switching vaults reloads the page.
    env.eval("localStorage.setItem('rv-last-file', 'Ideas.md');");
    env.eval("document.querySelector('#rv-st-badge').click();");
    env.sleep_ms(150);
    env.mark_page();
    env.eval(r#"[...document.querySelectorAll('#rv-vh-menu .rv-menu-item')].find(b => /Sandbox/.test(b.textContent)).click();"#);
    assert!(env.wait_new_page(15000), "switching to the sandbox should load the page again");
    let info = env.api_json("GET", "/api/vault-info", "");
    assert_eq!(info["sandbox"].as_bool(), Some(true));
    assert_eq!(info["name"].as_str(), Some("Rust Vault Sandbox"));

    // Reload to inspect sandbox UI phase
    env.reload();
    assert!(env.wait_until(r#"
        !!document.querySelector('#rv-sandbox-banner') &&
               document.querySelector('#rv-st-vault').textContent === 'Rust Vault Sandbox' &&
               document.querySelector('#rv-st-ready-text').textContent === 'Sandbox vault' &&
               document.querySelector('#rv-help-sandbox').textContent === 'Exit' &&
               [...document.querySelectorAll('#sidebar .sidebar-file')].map(e => e.dataset.file).sort().join(',') ===
               'Daily note.md,Guides/Formatting.md,Guides/Links and graph.md,Start here.md'
    "#, 8000), "the sandbox banner, status bar and files should show after a reload");

    let mp = info["mainPath"].as_str().unwrap().to_string();
    env.eval(&format!(
        "localStorage.setItem({}, JSON.stringify({{ 'rv-last-file': 'Welcome.md' }})); localStorage.setItem('rv-sandbox-from', {});",
        serde_json::to_string(&format!("rv-state:{mp}")).unwrap(),
        serde_json::to_string(&mp).unwrap()
    ));
    env.mark_page();
    env.eval("document.querySelector('#rv-sandbox-banner .rv-sb-exit').click();");
    assert!(env.wait_new_page(15000), "leaving the sandbox should load the page again");
    let back = env.api_json("GET", "/api/vault-info", "");
    assert_eq!(back["sandbox"].as_bool(), Some(false));
    assert_eq!(back["name"].as_str(), Some("vtest"));

    let errs = env.filtered_errors();
    assert!(errs.is_empty(), "stitch_and_sandbox errors: {errs:?}");
}

// Ported from tests/web/sketch-sync.test.js
#[test]
fn sketch_and_git_sync_suite() {
    let mut env = TestEnv::start(TestOpts::default());
    let v = env.vault_dir.clone();

    // Closing last right tab closes split
    assert_eq!(env.eval_bool("return JSON.parse(localStorage.getItem('rv-pane-b')||'{}').open === true;"), true);
    env.eval(r#"
        for (let i = 0; i < 4; i++) {
            const x = document.querySelector('.rv-b-tab .rv-b-tab-x');
            if (x) x.click();
        }
    "#);
    env.sleep_ms(300);
    assert!(env.eval_bool(r#"
        const st = JSON.parse(localStorage.getItem('rv-pane-b')||'{}');
        return st.open === false && st.closedByUser === true && st.tabs.length === 0;
    "#));

    // Sketch API safety checks
    let mk: serde_json::Value = serde_json::from_str(&env.api("POST", "/api/sketch?path=Draw.sketch", "", &[]).1).unwrap();
    let mk2: serde_json::Value = serde_json::from_str(&env.api("POST", "/api/sketch?path=Draw.sketch", "", &[]).1).unwrap();
    assert_eq!(mk["path"].as_str(), Some("Draw.sketch"));
    assert_eq!(mk2["path"].as_str(), Some("Draw 1.sketch"));
    assert_eq!(env.api("PUT", "/api/sketch?path=Draw.sketch", "[1]", &[]).0, 400);
    assert_eq!(env.api("PUT", "/api/sketch?path=Welcome.md", r#"{"elements":[]}"#, &[]).0, 400);
    assert_eq!(env.api("POST", &format!("/api/sketch?path={}", url_encode("../x.sketch")), "", &[]).0, 400);
    assert!(env.api("PUT", "/api/sketch?path=Draw.sketch", r#"{"elements":[]}"#, &[("Origin", "http://evil.example")]).0 >= 400);

    // Sketch UI + drawing + undo/redo + export
    env.eval(r#"[...document.querySelectorAll('.rv-nt-btn')].find(b => /New sketch/.test(b.textContent)).click();"#);
    assert!(env.wait_for("!!document.querySelector('#sketch-view') && !document.querySelector('#sketch-view').hidden", 5000));
    assert!(v.join("Untitled.sketch").exists());

    env.eval("window.openFile('Draw.sketch');");
    assert!(env.wait_for("window.rvSketchDebug().path === 'Draw.sketch' && !!document.querySelector('#sketch-view .rvsk-svg')", 5000));
    let sk_res = env.eval_str(r##"
        const svg = document.querySelector('#sketch-view .rvsk-svg');
        svg.setPointerCapture = () => {}; svg.releasePointerCapture = () => {};
        const ptr = (t, x, y) => svg.dispatchEvent(new MouseEvent(t, { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0 }));
        const key = (k, ex) => document.dispatchEvent(new KeyboardEvent('keydown', Object.assign({ key: k, bubbles: true, cancelable: true }, ex || {})));
        const d = () => window.rvSketchDebug();
        key('v'); if (d().tool !== 'select') return 'tool-select:' + d().tool;
        key('r'); if (d().tool !== 'rect') return 'tool-rect:' + d().tool;
        ptr('pointerdown', 100, 100); ptr('pointermove', 200, 160); ptr('pointerup', 200, 160);
        if (d().els.length !== 1 || d().els[0].t !== 'rect') return 'rect:' + JSON.stringify(d().els);
        document.querySelector('#sketch-view .rvsk-props [data-k="stroke"][data-v="#2563A8"]').click();
        if (d().els[0].stroke !== '#2563A8') return 'stroke:' + d().els[0].stroke;
        key('a'); ptr('pointerdown', 300, 300); ptr('pointermove', 420, 300); ptr('pointerup', 420, 300);
        if (d().els.length !== 2 || d().els[1].t !== 'arrow') return 'arrow:' + JSON.stringify(d().els);
        key('p'); ptr('pointerdown', 50, 400); [60,70,80,95].forEach(x => ptr('pointermove', x, 400 + x/10)); ptr('pointerup', 95, 410);
        if (d().els.length !== 3 || d().els[2].t !== 'pen') return 'pen:' + JSON.stringify(d().els);
        key('z', { metaKey: true }); if (d().els.length !== 2) return 'undo:' + d().els.length;
        key('z', { metaKey: true, shiftKey: true }); if (d().els.length !== 3) return 'redo:' + d().els.length;
        key('Escape'); key('a', { metaKey: true }); key('d', { metaKey: true }); if (d().els.length !== 6) return 'dup:' + d().els.length;
        key('Backspace'); if (d().els.length !== 3) return 'del:' + d().els.length;
        return 'ok';
    "##);
    assert_eq!(sk_res, "ok", "sketch interactions failed: {sk_res}");
    env.sleep_ms(900);
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(v.join("Draw.sketch")).unwrap()).unwrap();
    assert_eq!(saved["type"].as_str(), Some("rust-vault-sketch"));
    assert_eq!(saved["elements"].as_array().unwrap().len(), 3);
    env.eval(r#"document.querySelector('#sketch-view .rvsk-acts [data-a="export"]').click();"#);
    env.sleep_ms(600);
    assert!(v.join("Draw.svg").exists());
    assert_eq!(env.api("POST", "/api/sketch?export=svg&path=Draw.sketch", "<script>x</script>", &[]).0, 400);
    env.eval("window.openFile('Welcome.md');");
    env.sleep_ms(300);
    assert!(env.eval_bool("return document.querySelector('#sketch-view').hidden && !document.querySelector('#workspace-view').hidden;"));

    // GitHub sync API + real push to local bare repo
    let s = env.api_json("GET", "/api/git/state", "");
    assert_eq!(s["installed"].as_bool(), Some(true));
    assert_eq!(s["repo"].as_bool(), Some(false));
    assert!(env.api("POST", "/api/git/setup?name=a&email=a@b.c", "", &[("Origin", "http://evil.example")]).0 >= 400);
    assert_eq!(env.api("POST", "/api/git/setup?name=Tess&email=nope", "", &[]).0, 400);
    assert_eq!(env.api("POST", &format!("/api/git/setup?name=Tess&email={}", url_encode("tess@example.com")), "", &[]).0, 200);
    for bad in ["notes", "-u https://x/y", "/tmp/repo", "file:///tmp/x", "ext::sh -c x"] {
        assert_eq!(env.api("POST", &format!("/api/git/remote?url={}", url_encode(bad)), "", &[]).0, 400, "should refuse {bad}");
    }
    assert_eq!(env.api("POST", &format!("/api/git/remote?url={}", url_encode("git@github.com:someone/notes.git")), "", &[]).0, 200);
    assert_eq!(env.api_json("GET", "/api/git/state", "")["web"].as_str(), Some("https://github.com/someone/notes"));
    assert_eq!(env.api("POST", "/api/git/settings?auto_minutes=7", "", &[]).0, 400);
    assert_eq!(env.api("POST", "/api/git/settings?auto_minutes=15", "", &[]).0, 200);

    let bare = env.tmp_dir.join("bare.git");
    assert!(Command::new("git").args(["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]).status().unwrap().success());
    assert!(Command::new("git").args(["-C", v.to_str().unwrap(), "remote", "set-url", "origin", bare.to_str().unwrap()]).status().unwrap().success());
    std::fs::write(v.join("Synced.md"), "# Synced\n").unwrap();
    env.eval("window.switchDesktopView('sync');");
    assert!(env.wait_for("document.querySelectorAll('#rv-git .rvg-step').length === 5 && !!document.querySelector('#rv-git [data-g=\"sync\"]')", 6000));
    env.eval(r#"document.querySelector('#rv-git [data-g="sync"]').click();"#);
    env.sleep_ms(1400);
    let synced = env.api_json("GET", "/api/git/state", "");
    assert_eq!(synced["upstream"].as_str(), Some("origin/main"));
    let show = String::from_utf8_lossy(&Command::new("git").args(["--git-dir", bare.to_str().unwrap(), "show", "main:Synced.md"]).output().unwrap().stdout).into_owned();
    assert_eq!(show, "# Synced\n");

    env.api("POST", "/api/switch-vault?to=sandbox", "", &[]);
    assert_eq!(env.api("POST", "/api/git/setup?name=a&email=a%40b.c", "", &[]).0, 400);
    env.api("POST", "/api/switch-vault?to=main", "", &[]);

    let errs = env.filtered_errors();
    assert!(errs.is_empty(), "sketch_sync errors: {errs:?}");
}
