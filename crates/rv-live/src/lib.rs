//! WebAssembly wrapper around `src/live_parse.rs` for the CodeMirror 6 Live Preview editor.
//! Zero extra crates (`wasm-bindgen` not required): exposes a tiny linear-memory JSON ABI.

#[path = "../../../src/live_parse.rs"]
pub mod live_parse;

use std::cell::Cell;
use std::slice;

use serde::Deserialize;

thread_local! {
    static LAST_LEN: Cell<usize> = const { Cell::new(0) };
}

fn read_str(ptr: *const u8, len: usize) -> &'static str {
    if len == 0 || ptr.is_null() {
        return "";
    }
    let bytes = unsafe { slice::from_raw_parts(ptr, len) };
    std::str::from_utf8(bytes).unwrap_or("")
}

fn write_out(mut bytes: Vec<u8>) -> *mut u8 {
    let len = bytes.len();
    LAST_LEN.with(|c| c.set(len));
    bytes.shrink_to_fit();
    let ptr = bytes.as_mut_ptr();
    std::mem::forget(bytes);
    ptr
}

#[unsafe(no_mangle)]
pub extern "C" fn rv_alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len.max(1));
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

#[unsafe(no_mangle)]
pub extern "C" fn rv_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        unsafe {
            let _ = Vec::from_raw_parts(ptr, 0, len.max(1));
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rv_last_len() -> usize {
    LAST_LEN.with(|c| c.get())
}

#[unsafe(no_mangle)]
pub extern "C" fn rv_inline_html(ptr: *const u8, len: usize) -> *mut u8 {
    let out = live_parse::inline_html(read_str(ptr, len));
    write_out(out.into_bytes())
}

#[unsafe(no_mangle)]
pub extern "C" fn rv_block_html(ptr: *const u8, len: usize) -> *mut u8 {
    let input = read_str(ptr, len);
    let lines: Vec<&str> = input.split('\n').collect();
    let out = live_parse::block_html(&lines);
    write_out(out.into_bytes())
}

#[unsafe(no_mangle)]
pub extern "C" fn rv_callout_meta(ptr: *const u8, len: usize) -> *mut u8 {
    let (icon, color) = live_parse::callout_meta(read_str(ptr, len));
    let json = serde_json::json!({ "icon": icon, "color": color }).to_string();
    write_out(json.into_bytes())
}

#[derive(Deserialize)]
struct PlanInput {
    doc: String,
    #[serde(default)]
    selections: Vec<(usize, usize)>,
    #[serde(default, rename = "codeBlockLangs")]
    code_block_langs: Vec<String>,
}

fn utf16_to_byte(doc: &str, u16_pos: usize) -> usize {
    let mut cur_u16 = 0usize;
    for (idx, ch) in doc.char_indices() {
        if cur_u16 >= u16_pos {
            return idx;
        }
        cur_u16 += ch.len_utf16();
    }
    doc.len()
}

#[unsafe(no_mangle)]
pub extern "C" fn rv_plan(ptr: *const u8, len: usize) -> *mut u8 {
    let raw = read_str(ptr, len);
    let json = match serde_json::from_str::<PlanInput>(raw) {
        Ok(inp) => {
            let sels: Vec<(usize, usize)> = inp
                .selections
                .into_iter()
                .map(|(a, b)| (utf16_to_byte(&inp.doc, a), utf16_to_byte(&inp.doc, b)))
                .collect();
            let langs: Vec<&str> = inp.code_block_langs.iter().map(|s| s.as_str()).collect();
            let plan = live_parse::build_live_plan(&inp.doc, &sels, &langs);
            let u16_plan = live_parse::to_utf16_decos(&inp.doc, plan);
            serde_json::to_string(&u16_plan).unwrap_or_else(|_| "[]".to_string())
        }
        Err(_) => "[]".to_string(),
    };
    write_out(json.into_bytes())
}

#[derive(Deserialize)]
struct SlashInput {
    doc: String,
    pos: usize,
}

#[unsafe(no_mangle)]
pub extern "C" fn rv_slash_trigger(ptr: *const u8, len: usize) -> *mut u8 {
    let raw = read_str(ptr, len);
    let json = match serde_json::from_str::<SlashInput>(raw) {
        Ok(inp) => {
            let bpos = utf16_to_byte(&inp.doc, inp.pos);
            let spans = live_parse::collect_code_spans(&inp.doc);
            let res = live_parse::slash_trigger(&inp.doc, bpos, &spans).map(|mut t| {
                t.from = inp.doc[..t.from].encode_utf16().count();
                t
            });
            serde_json::to_string(&res).unwrap_or_else(|_| "null".to_string())
        }
        Err(_) => "null".to_string(),
    };
    write_out(json.into_bytes())
}

#[unsafe(no_mangle)]
pub extern "C" fn rv_frontmatter(ptr: *const u8, len: usize) -> *mut u8 {
    let doc = read_str(ptr, len);
    let res = live_parse::parse_frontmatter(doc).map(|mut fm| {
        fm.to = doc[..fm.to].encode_utf16().count();
        fm
    });
    let json = serde_json::to_string(&res).unwrap_or_else(|_| "null".to_string());
    write_out(json.into_bytes())
}
