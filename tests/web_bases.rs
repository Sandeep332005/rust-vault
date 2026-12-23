mod common;

use common::{TestEnv, TestOpts};

// Ported from tests/web/bases.test.js
#[test]
fn bases_suite() {
    let mut env = TestEnv::start(TestOpts::default());
    let v = env.vault_dir.clone();

    assert!(env.eval_bool(r#"
        const bf = document.querySelector('#sidebar .sidebar-file[data-file="Projects.base"]');
        return bf && /BASE/.test(bf.textContent);
    "#));
    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="Projects.base"]').click();"#);
    assert!(env.wait_for("!document.querySelector('#base-view').hidden && !!document.querySelector('#base-view .rvb-table tbody tr[data-path]')", 8000));

    let notes = env.api_json("GET", "/api/notes-meta", "");
    let non_tmpl: Vec<&serde_json::Value> = notes
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| !r["path"].as_str().unwrap_or("").starts_with("templates/"))
        .collect();
    let expected_n = non_tmpl.len();
    let rust_n = non_tmpl
        .iter()
        .filter(|r| {
            r["tags"]
                .as_array()
                .is_some_and(|ts| ts.iter().any(|t| {
                    let s = t.as_str().unwrap_or("");
                    s == "rust" || s.starts_with("rust/")
                }))
        })
        .count();

    assert_eq!(env.eval("return document.querySelectorAll('#base-view .rvb-table tbody tr[data-path]').length;").as_u64(), Some(expected_n as u64));
    assert_eq!(env.eval_str("return [...document.querySelectorAll('#base-view .rvb-table th .rvb-th-label')].map(x => x.textContent).join('|');"), "file name|tags|status|Last edited");
    assert!(env.eval_bool(&format!("return new RegExp('^{expected_n} results').test(document.querySelector('#base-view .rvb-results').textContent);")));
    assert!(env.eval_bool("return document.querySelectorAll('#base-view td[data-col=tags] .rvb-pill').length > 0;"));
    assert!(env.eval_bool(r#"return [...document.querySelectorAll('#base-view td[data-col="formula.age"]')].some(td => /ago|second/.test(td.textContent));"#));

    // Switch views
    env.eval(r#"
        document.querySelector('#base-view [data-act=views]').click();
    "#);
    env.sleep_ms(80);
    env.eval(r#"[...document.querySelectorAll('.rvb-pop .rvb-menu-item')].find(b => b.children[1].textContent === 'Board').click();"#);
    env.sleep_ms(400);
    assert_eq!(env.eval("return document.querySelectorAll('#base-view .rvb-card').length;").as_u64(), Some(expected_n as u64));
    assert!(env.eval("return document.querySelectorAll('#base-view .rvb-group-head').length;").as_u64().unwrap_or(0) >= 2);

    env.eval(r#"document.querySelector('#base-view [data-act=views]').click();"#);
    env.sleep_ms(80);
    env.eval(r#"[...document.querySelectorAll('.rvb-pop .rvb-menu-item')].find(b => b.children[1].textContent === 'Rust only').click();"#);
    env.sleep_ms(400);
    assert_eq!(env.eval("return document.querySelectorAll('#base-view .rvb-list li').length;").as_u64(), Some(rust_n as u64));

    env.eval(r#"document.querySelector('#base-view [data-act=views]').click();"#);
    env.sleep_ms(80);
    env.eval(r#"[...document.querySelectorAll('.rvb-pop .rvb-menu-item')].find(b => b.children[1].textContent === 'All notes').click();"#);
    env.sleep_ms(400);

    // Sort descending by status
    env.eval(r#"document.querySelector('#base-view th[data-col=status]').click();"#);
    env.sleep_ms(80);
    env.eval(r#"[...document.querySelectorAll('.rvb-pop .rvb-menu-item')].find(b => /Sort descending/.test(b.textContent)).click();"#);
    env.sleep_ms(900);
    let saved_base = std::fs::read_to_string(v.join("Projects.base")).unwrap();
    assert!(saved_base.contains("property: status") && saved_base.contains("direction: DESC"));
    assert!(env.eval_bool("return !!document.querySelector('#base-view th[data-col=status] .rvb-th-sort');"));

    // Edit cell -> front matter
    env.eval(r#"document.querySelector('#base-view tr[data-path="projects/Learning Rust.md"] td[data-col=status]').click();"#);
    env.sleep_ms(80);
    assert!(env.eval_bool(r#"
        const inp = document.querySelector('#base-view tr[data-path="projects/Learning Rust.md"] td[data-col=status] input.rvb-input');
        if (!inp) return false;
        inp.value = 'active';
        inp.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
        return true;
    "#));
    env.sleep_ms(1200);
    let lr = std::fs::read_to_string(v.join("projects/Learning Rust.md")).unwrap();
    assert!(lr.contains("status: active") && lr.contains("# Learning Rust"));

    // Filter panel
    env.eval(r#"document.querySelector('#base-view [data-act=filter]').click();"#);
    env.sleep_ms(80);
    assert_eq!(env.eval("return document.querySelectorAll('.rvb-pop .rvb-fsec').length;").as_u64(), Some(2));
    env.eval(r#"
        document.querySelector('.rvb-pop .rvb-fsec[data-scope=view] [data-add=row]').click();
    "#);
    env.sleep_ms(80);
    env.eval(r#"
        const row = document.querySelector('.rvb-pop .rvb-fsec[data-scope=view] .rvb-row');
        row.querySelector('.rvb-prop').value = 'status';
        row.querySelector('.rvb-op').value = 'is';
        row.querySelector('.rvb-val').value = 'active';
        row.querySelector('.rvb-prop').dispatchEvent(new Event('change'));
    "#);
    env.sleep_ms(900);
    assert!(std::fs::read_to_string(v.join("Projects.base")).unwrap().contains(r#"status == "active""#));
    env.eval(r#"document.querySelector('.rvb-pop .rvb-fsec[data-scope=view] .rvb-x').click();"#);
    env.sleep_ms(900);
    assert_eq!(env.eval("return document.querySelectorAll('#base-view .rvb-table tbody tr[data-path]').length;").as_u64(), Some(expected_n as u64));
    env.eval(r#"document.body.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));"#);

    // Toggle property column
    env.eval(r#"document.querySelector('#base-view [data-act=props]').click();"#);
    env.sleep_ms(80);
    env.eval(r#"
        const mt = [...document.querySelectorAll('.rvb-pop .rvb-prop-row')].find(r => r.dataset.id === 'file.mtime');
        mt.querySelector('input').click();
        mt.querySelector('input').dispatchEvent(new Event('change'));
    "#);
    env.sleep_ms(800);
    assert!(env.eval_bool(r#"return !!document.querySelector('#base-view th[data-col="file.mtime"]');"#));

    // Search
    env.eval(r#"
        document.querySelector('#base-view [data-act=search]').click();
    "#);
    env.sleep_ms(200);
    env.eval(r#"
        const si = document.querySelector('#base-view .rvb-search');
        si.value = 'learning'; si.dispatchEvent(new Event('input'));
    "#);
    env.sleep_ms(600);
    let sr_len = env.eval("return document.querySelectorAll('#base-view .rvb-table tbody tr[data-path]').length;").as_u64().unwrap_or(0);
    assert!(sr_len > 0 && (sr_len as usize) < expected_n);

    // Open note from table
    env.eval(r#"
        const si = document.querySelector('#base-view .rvb-search');
        si.value = ''; si.dispatchEvent(new Event('input'));
    "#);
    env.sleep_ms(600);
    env.eval(r#"document.querySelector('#base-view tr[data-path="Ideas.md"] .rvb-note').click();"#);
    assert!(env.wait_for("document.querySelector('#base-view').hidden && /Ideas/.test((document.querySelector('#rv-cm-mount .cm-content')||{}).textContent||'')", 6000));

    // ```base block in Live Preview
    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="Dashboard.md"]').click();"#);
    assert!(env.wait_for("!!document.querySelector('#rv-cm-mount .cm-rv-codewidget-base .rvb-table tbody tr[data-path]')", 8000));
    assert_eq!(
        env.eval("return document.querySelectorAll('#rv-cm-mount .cm-rv-codewidget-base .rvb-table tbody tr[data-path]').length;").as_u64(),
        Some(rust_n as u64)
    );

    // New base from New tab
    env.eval(r#"document.querySelector('#btn-new-tab').click();"#);
    env.sleep_ms(300);
    env.eval(r#"[...document.querySelectorAll('#new-tab-page .rv-nt-btn')].find(b => /New base/.test(b.textContent)).click();"#);
    assert!(env.wait_for("!document.querySelector('#base-view').hidden && !!document.querySelector('#base-view .rvb-table')", 6000));
    assert!(v.join("Untitled.base").exists());

    let errs = env.filtered_errors();
    assert!(errs.is_empty(), "bases errors: {errs:?}");
}

// Ported from tests/web/base-summaries.test.js
#[test]
fn base_summaries_suite() {
    let mut env = TestEnv::start(TestOpts::default());
    let v = env.vault_dir.clone();

    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="Books2.base"]').click();"#);
    assert!(env.wait_for("document.querySelectorAll('#base-view tbody tr[data-path]').length === 2", 8000));
    assert_eq!(env.eval_str(r#"return document.querySelector('#base-view tfoot td[data-col="pages"]').textContent.trim();"#), "Sum 600");
    assert_eq!(env.eval("return document.querySelectorAll('#base-view td[data-col=done] .rvb-check').length;").as_u64(), Some(2));

    let pick = |env: &mut TestEnv, col: &str, label: &str| {
        env.eval(&format!(r#"document.querySelector('#base-view tfoot td[data-col="{col}"]').click();"#));
        env.sleep_ms(60);
        env.eval(&format!(r#"[...document.querySelectorAll('.rvb-pop .rvb-menu-item')].find(b => b.children[1].textContent === '{label}').click();"#));
        env.sleep_ms(800);
        env.eval_str(&format!(r#"return document.querySelector('#base-view tfoot td[data-col="{col}"]').textContent.trim();"#))
    };

    assert_eq!(pick(&mut env, "pages", "Average"), "Average 200");
    assert_eq!(pick(&mut env, "pages", "Median"), "Median 200");
    assert_eq!(pick(&mut env, "pages", "Range"), "Range 200");
    assert_eq!(pick(&mut env, "done", "Checked"), "Checked 2");
    assert_eq!(pick(&mut env, "finished", "Latest"), "Latest 2025-03-01");
    assert_eq!(pick(&mut env, "finished", "Date range"), "Date range 59 days");
    assert_eq!(pick(&mut env, "file.name", "Unique"), "Unique 3");

    let saved = std::fs::read_to_string(v.join("Books2.base")).unwrap();
    assert!(saved.contains("pages: Range") && saved.contains("done: Checked") && saved.contains("finished: Date range") && saved.contains("file.name: Unique"));

    assert!(pick(&mut env, "done", "None").contains("Summarize"));
    assert!(!std::fs::read_to_string(v.join("Books2.base")).unwrap().contains("done: Checked"));

    // Custom summary formula (bad then good)
    let answer = |env: &mut TestEnv, val: &str| {
        env.eval(&format!(r#"
            const i = document.querySelector('.rv-modal-body input');
            i.value = {val_json};
            i.dispatchEvent(new KeyboardEvent('keydown', {{ key: 'Enter', bubbles: true }}));
        "#, val_json = serde_json::to_string(val).unwrap()));
        env.sleep_ms(180);
    };
    env.eval(r#"document.querySelector('#base-view tfoot td[data-col=pages]').click();"#);
    env.sleep_ms(60);
    env.eval(r#"[...document.querySelectorAll('.rvb-pop .rvb-menu-item')].find(b => /Custom summary/.test(b.textContent)).click();"#);
    env.sleep_ms(120);
    answer(&mut env, "Max over 150");
    answer(&mut env, "values.sum(");
    env.sleep_ms(800);
    assert!(env.eval_str(r#"return document.querySelector('#base-view tfoot td[data-col="pages"]').textContent.trim();"#).contains("Error"));

    env.eval(r#"document.querySelector('#base-view tfoot td[data-col=pages]').click();"#);
    env.sleep_ms(60);
    env.eval(r#"[...document.querySelectorAll('.rvb-pop .rvb-menu-item')].find(b => /Custom summary/.test(b.textContent)).click();"#);
    env.sleep_ms(120);
    answer(&mut env, "Total");
    answer(&mut env, "values.sum() + 1");
    env.sleep_ms(800);
    assert_eq!(env.eval_str(r#"return document.querySelector('#base-view tfoot td[data-col="pages"]').textContent.trim();"#), "Total 601");

    // Split to right pane
    env.eval(r#"document.querySelector('#base-view [data-act=split]').click();"#);
    assert!(env.wait_for("!!document.querySelector('#rv-b-body .rvb-table')", 6000));
    assert_eq!(env.eval_str(r#"return document.querySelector('#rv-b-body tfoot td[data-col="pages"]').textContent.trim();"#), "Total 601");
    assert_eq!(pick(&mut env, "pages", "Max"), "Max 300");
    assert!(env.wait_for(r#"document.querySelector('#rv-b-body tfoot td[data-col="pages"]').textContent.trim() === 'Max 300'"#, 4000));

    // Cmd+Alt+click opens another base on the right
    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="Projects.base"]').dispatchEvent(new MouseEvent('click', { bubbles: true, metaKey: true, altKey: true }));"#);
    assert!(env.wait_for("document.querySelectorAll('#rv-b-body tbody tr[data-path]').length > 5", 6000));
    assert_eq!(env.eval("return [...document.querySelectorAll('#rv-b-tabs .rv-b-tab')].filter(t => /table_view/.test(t.textContent)).length;").as_u64(), Some(2));

    let before_bases = std::fs::read_dir(&v).unwrap().filter_map(|e| e.ok()).filter(|e| e.path().extension().is_some_and(|x| x == "base")).count();
    env.eval(r#"
        const plus = document.querySelector('#rv-b-new') || [...document.querySelectorAll('#rv-pane-b button')].find(b => /add/.test(b.textContent) && /new tab/i.test(b.title));
        if (plus) plus.click();
    "#);
    env.sleep_ms(300);
    env.eval(r#"[...document.querySelectorAll('#rv-b-body .rv-nt-btn')].find(b => /New base/.test(b.textContent)).click();"#);
    env.sleep_ms(1200);
    let after_bases = std::fs::read_dir(&v).unwrap().filter_map(|e| e.ok()).filter(|e| e.path().extension().is_some_and(|x| x == "base")).count();
    assert_eq!(after_bases, before_bases + 1);

    let errs = env.filtered_errors();
    assert!(errs.is_empty(), "base_summaries errors: {errs:?}");
}

// Ported from tests/web/map.test.js
#[test]
fn map_suite() {
    let mut env = TestEnv::start(TestOpts {
        extra_fixture: Some("map"),
        ..Default::default()
    });
    let v = env.vault_dir.clone();

    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="Places.base"]').click();"#);
    assert!(env.wait_for("document.querySelectorAll('#base-view .leaflet-marker-icon.rvb-pin').length === 3", 10000));
    assert!(env.eval_bool(r#"return /2 notes without/.test(document.querySelector('#base-view .rvb-map-note').textContent);"#));
    assert!(env.eval_bool(r#"
        const cs = [...document.querySelectorAll('#base-view .leaflet-marker-icon.rvb-pin')].map(p => p.querySelector('span').getAttribute('style'));
        return cs.some(c => /#2e86de/.test(c)) && cs.some(c => /#00aa00/.test(c)) && cs.some(c => /7b0015/.test(c));
    "#));
    assert!(env.eval_bool(r#"return /OpenStreetMap/.test((document.querySelector('.leaflet-control-attribution')||{}).textContent||'');"#));

    // Popup + open note
    env.eval(r#"
        const london = [...document.querySelectorAll('#base-view .leaflet-marker-icon.rvb-pin')].find(p => p.title === 'London');
        london.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    "#);
    assert!(env.wait_for("!!document.querySelector('.leaflet-popup-content .rvb-popup')", 4000));
    assert!(env.eval_bool(r#"return /London/.test(document.querySelector('.leaflet-popup-content .rvb-popup').textContent);"#));
    env.eval(r#"document.querySelector('.leaflet-popup-content .rvb-popup [data-open]').click();"#);
    assert!(env.wait_for("/# London/.test(document.querySelector('#editor-textarea').value || '')", 6000));

    // Switch table -> Show as map
    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="Places.base"]').click();"#);
    assert!(env.wait_for("!!document.querySelector('#base-view [data-act=views]')", 6000));
    env.eval(r#"document.querySelector('#base-view [data-act=views]').click();"#);
    env.sleep_ms(60);
    env.eval(r#"[...document.querySelectorAll('.rvb-pop .rvb-menu-item')].find(b => b.children[1].textContent === 'Table').click();"#);
    assert!(env.wait_for("document.querySelectorAll('#base-view tbody tr[data-path]').length === 5", 5000));
    env.eval(r#"document.querySelector('#base-view [data-act=views]').click();"#);
    env.sleep_ms(60);
    env.eval(r#"[...document.querySelectorAll('.rvb-pop .rvb-menu-item')].find(b => b.children[1].textContent === 'Show as map').click();"#);
    assert!(env.wait_for("document.querySelectorAll('#base-view .leaflet-marker-icon').length === 3", 6000));
    let places = std::fs::read_to_string(v.join("Places.base")).unwrap();
    assert!(places.contains("type: map") && places.contains("name: Table"));

    // Embedded in Trip.md
    env.eval(r#"document.querySelector('#sidebar .sidebar-file[data-file="Trip.md"]').click();"#);
    assert!(env.wait_for("document.querySelectorAll('#rv-cm-mount .rvb-embed-slot .leaflet-marker-icon').length === 3", 10000));

    let errs = env.filtered_errors();
    assert!(errs.is_empty(), "map errors: {errs:?}");
}
