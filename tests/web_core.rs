mod common;

use common::{url_encode, TestEnv, TestOpts};

// Ported from tests/web/startup.test.js + editor/test/find.test.mjs
#[test]
fn startup_and_live_wasm_and_find() {
    let mut env = TestEnv::start(TestOpts::default());

    // Confirm Rust/WASM live-preview engine actually loads and responds in Chrome.
    let wasm_status: u16 = env.api("GET", "/assets/rv-live.wasm", "", &[]).0;
    assert_eq!(wasm_status, 200, "/assets/rv-live.wasm must be served");

    // Reading view ```base table on Dashboard.md.
    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="Dashboard.md"]').click();"#);
    assert!(
        env.wait_for("!!document.querySelector('#preview-content .rvb-embed .rvb-table, #rv-cm-mount .cm-rv-codewidget-base .rvb-table')", 8000),
        "Dashboard.md should render its ```base table"
    );
    let rows = env
        .eval("return document.querySelectorAll('#preview-content .rvb-embed .rvb-table tbody tr[data-path], #rv-cm-mount .cm-rv-codewidget-base .rvb-table tbody tr[data-path]').length;")
        .as_u64()
        .unwrap_or(0);
    assert!(rows > 0, "```base table should have rows, got {rows}");

    // Verify Live Preview decorations are actually coming from rv-live.wasm.
    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="Welcome.md"]').click();"#);
    assert!(
        env.wait_for("document.querySelectorAll('#rv-cm-mount .cm-rv-h').length > 0", 8000),
        "Welcome.md should render Live Preview headings via rv-live.wasm"
    );

    // Ported from editor/test/find.test.mjs
    let find_ok = env.eval_bool(r#"
        const ed = window.RVEditor.create(Object.assign(document.createElement('div'), { id: 'rv-find-tmp' }), { doc: 'hello world hello' });
        document.body.appendChild(ed.view.dom.parentElement);
        const opened = ed.find() === true && !!document.querySelector('.cm-search');
        const focusedSearch = document.activeElement && document.activeElement.name === 'search';
        ed.find(true);
        const focusedReplace = document.activeElement && document.activeElement.name === 'replace';
        ed.view.dom.parentElement.remove();
        ed.destroy();
        return opened && focusedSearch && focusedReplace;
    "#);
    assert!(find_ok, "RVEditor find() and replace focus should work in Chrome");

    let errs = env.filtered_errors();
    assert!(errs.is_empty(), "startup errors: {errs:?}");
}

// Ported from tests/web/vault-name.test.js
#[test]
fn vault_name_suite() {
    let mut env = TestEnv::start(TestOpts::default());
    let v = env.vault_dir.clone();

    assert_eq!(env.api_json("GET", "/api/vault-info", "")["name"].as_str(), Some("vtest"));

    env.eval(r#"
        document.querySelector('#vault-switcher-btn').click();
    "#);
    env.sleep_ms(150);
    env.eval(r#"
        [...document.querySelectorAll('#rv-vh-menu .rv-menu-item')].find(b => /Rename vault/.test(b.textContent)).click();
    "#);
    env.sleep_ms(200);
    env.eval(r#"
        const i = document.querySelector('.rv-modal-body input');
        i.value = 'Rust Vault';
        i.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    "#);
    env.sleep_ms(400);

    let info = env.api_json("GET", "/api/vault-info", "");
    assert_eq!(info["name"].as_str(), Some("Rust Vault"));
    assert_eq!(info["mainName"].as_str(), Some("Rust Vault"));
    assert_eq!(env.eval_str("return document.querySelector('#rv-st-vault').textContent;"), "Rust Vault");
    assert_eq!(env.eval_str("return document.querySelector('#vault-name-label').textContent;"), "Rust Vault");
    let cfg: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(v.join(".rust-vault/vault.json")).unwrap()).unwrap();
    assert_eq!(cfg["name"].as_str(), Some("Rust Vault"));

    // Reject newline
    let (st, _) = env.api("POST", &format!("/api/vault-name?name={}", url_encode("a\nb")), "", &[]);
    assert_eq!(st, 400);
    assert_eq!(env.api_json("GET", "/api/vault-info", "")["name"].as_str(), Some("Rust Vault"));

    // Reject cross-origin
    let (st, _) = env.api("POST", "/api/vault-name?name=x", "", &[("Origin", "http://evil.example")]);
    assert!(st >= 400);
    assert_eq!(env.api_json("GET", "/api/vault-info", "")["name"].as_str(), Some("Rust Vault"));

    // Empty name reverts to folder name
    env.api("POST", "/api/vault-name?name=", "", &[]);
    assert_eq!(env.api_json("GET", "/api/vault-info", "")["name"].as_str(), Some("vtest"));
    assert!(!v.join(".rust-vault/vault.json").exists());

    // Sandbox cannot be renamed
    env.api("POST", "/api/switch-vault?to=sandbox", "", &[]);
    let (st, _) = env.api("POST", "/api/vault-name?name=x", "", &[]);
    assert_eq!(st, 400);
    env.api("POST", "/api/switch-vault?to=main", "", &[]);

    let errs = env.filtered_errors();
    assert!(errs.is_empty(), "vault_name errors: {errs:?}");
}

// Ported from tests/web/interaction.test.js (plain + lived-in.json)
#[test]
fn interaction_plain_and_lived_in() {
    for lived in [false, true] {
        let preload = if lived {
            r#"localStorage.setItem('rv-pane-b', JSON.stringify({open:false,width:50,tabs:[]}));
               localStorage.setItem('rv-settings', JSON.stringify({defaultTabView:'preview',showRibbon:true}));
               localStorage.setItem('rv-sides', JSON.stringify({left:false,right:false}));"#
        } else {
            ""
        };
        let mut env = TestEnv::start(TestOpts { preload_js: preload, ..Default::default() });
        env.eval(r#"
            const f = [...document.querySelectorAll('#sidebar .sidebar-file')].find(b => /Learning Rust/.test(b.textContent)) || document.querySelector('#sidebar .sidebar-file');
            if (f) f.click();
        "#);
        env.sleep_ms(1200);
        if !lived {
            assert!(env.wait_for("!!document.querySelector('#rv-cm-mount .cm-content')", 5000), "editor should mount");
            assert!(env.eval_bool("return document.querySelectorAll('#rv-cm-mount .cm-rv-h').length > 0;"), "headings styled");
        }
        env.eval(r#"
            document.dispatchEvent(new KeyboardEvent('keydown', { key: 'b', metaKey: true, bubbles: true }));
            const plus = document.getElementById('btn-new-tab'); if (plus) plus.click();
        "#);
        env.sleep_ms(300);
        assert!(env.eval_bool("return !document.getElementById('new-tab-page').hidden;"), "new tab page visible");
        env.eval(r#"
            const nc = [...document.querySelectorAll('#new-tab-page .rv-nt-btn')].find(b => /New canvas/.test(b.textContent));
            if (nc) nc.click();
        "#);
        assert!(env.wait_for("!document.getElementById('canvas-view').hidden && !!document.querySelector('.rvc')", 6000), "canvas opened");
        env.eval("const add = document.querySelector('.rvc-toolbar button'); if (add) add.click();");
        env.sleep_ms(900);
        assert!(env.eval_bool("return document.querySelectorAll('.rvc-node').length > 0;"), "canvas card added");
        let errs = env.filtered_errors();
        assert!(errs.is_empty(), "interaction (lived={lived}) errors: {errs:?}");
    }
}

// Ported from tests/web/polish.test.js
#[test]
fn polish_suite() {
    let mut env = TestEnv::start(TestOpts::default());

    assert!(
        env.eval_bool(r#"
            const tabs = [...document.querySelectorAll('#tab-list [data-tab-id]')].map(e => e.textContent.trim());
            return tabs.length === 1 && /New tab/.test(tabs[0]) && !document.querySelector('#new-tab-page').hidden;
        "#),
        "first tab is a New tab"
    );
    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="Welcome.md"]').click();"#);
    assert!(
        env.wait_for("document.querySelectorAll('#tab-list [data-tab-id]').length === 1 && /Welcome/.test(document.querySelector('#tab-list [data-tab-id]').textContent) && document.querySelector('#new-tab-page').hidden", 6000),
        "opening Welcome takes over New tab"
    );

    let (_, files) = env.api("GET", "/api/files", "", &[]);
    assert!(!files.contains("vault-history"), ".vault-history must not be indexed");
    assert!(!env.eval_bool("return [...document.querySelectorAll('#sidebar [data-file]')].some(e => /vault-history/.test(e.dataset.file));"));
    let (_, search) = env.api("GET", &format!("/api/search?q={}", url_encode("older snapshot")), "", &[]);
    assert!(!search.contains("vault-history") && !search.contains("older snapshot"), "snapshots must not be searchable");

    assert!(env.eval_bool(r#"
        const css = [...document.querySelectorAll('style')].map(x => x.textContent).join('\n');
        return /#rv-app input\[type=checkbox\][^{]*\{color:var\(--rv-accent\)/.test(css) &&
               /\.rv-sandbox-banner\{position:fixed;bottom:40px;right:16px/.test(css);
    "#));

    env.eval(r#"window.dispatchEvent(new ErrorEvent('error', { message: 'ResizeObserver loop completed with undelivered notifications.' }));"#);
    env.sleep_ms(100);
    assert!(!env.eval_bool("return [...document.querySelectorAll('body *')].some(e => /^rust-vault error: ResizeObserver/.test(e.textContent || ''));"));

    let errs = env.filtered_errors();
    assert!(errs.is_empty(), "polish errors: {errs:?}");
}
