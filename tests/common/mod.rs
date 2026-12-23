//! Zero-dependency Chrome DevTools Protocol (CDP) harness for browser integration tests.
//!
//! Spawns the compiled `rust-vault` binary against a fresh copy of `tests/fixtures/vault`,
//! launches real headless Chrome/Chromium, and drives the live app over RFC 6455 WebSocket.

#![allow(dead_code)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

static COUNTER: AtomicU64 = AtomicU64::new(1);

// ─── Minimal SHA-1 + Base64 for RFC 6455 WebSocket handshake ─────────────────

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for i in 0..80 {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(w[i]);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, val) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&val.to_be_bytes());
    }
    out
}

fn base64_encode(input: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = *chunk.get(1).unwrap_or(&0) as usize;
        let b2 = *chunk.get(2).unwrap_or(&0) as usize;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[(n >> 18) & 63] as char);
        out.push(T[(n >> 12) & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n & 63] as char } else { '=' });
    }
    out
}

// ─── Minimal HTTP/1.1 helper ─────────────────────────────────────────────────

pub fn http_request(
    host: &str,
    port: u16,
    method: &str,
    path: &str,
    body: &str,
    headers: &[(&str, &str)],
) -> Result<(u16, String, HashMap<String, String>), String> {
    let mut stream = TcpStream::connect((host, port)).map_err(|e| format!("connect {host}:{port}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n");
    if !body.is_empty() || matches!(method, "POST" | "PUT" | "PATCH") {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    stream.write_all(req.as_bytes()).map_err(|e| format!("write: {e}"))?;

    let mut raw = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut tmp).map_err(|e| format!("read head: {e}"))?;
        if n == 0 {
            return Err("empty HTTP response".into());
        }
        raw.extend_from_slice(&tmp[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
    let mut lines = head.lines();
    let status_line = lines.next().unwrap_or("");
    let status: u16 = status_line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut hdrs = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            hdrs.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let mut body_bytes = raw[header_end..].to_vec();
    if let Some(cl) = hdrs.get("content-length").and_then(|v| v.parse::<usize>().ok()) {
        while body_bytes.len() < cl {
            let n = stream.read(&mut tmp).map_err(|e| format!("read body: {e}"))?;
            if n == 0 {
                break;
            }
            body_bytes.extend_from_slice(&tmp[..n]);
        }
        body_bytes.truncate(cl);
    } else {
        let _ = stream.read_to_end(&mut body_bytes);
    }
    let resp_body = String::from_utf8_lossy(&body_bytes).into_owned();
    let decoded = if hdrs.get("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked")) {
        decode_chunked(&resp_body)
    } else {
        resp_body
    };
    Ok((status, decoded, hdrs))
}

fn decode_chunked(input: &str) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some((len_str, after)) = rest.split_once("\r\n") {
        let len = usize::from_str_radix(len_str.trim(), 16).unwrap_or(0);
        if len == 0 || after.len() < len {
            break;
        }
        out.push_str(&after[..len]);
        rest = after[len..].strip_prefix("\r\n").unwrap_or(&after[len..]);
    }
    out
}

pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

pub fn find_chrome() -> PathBuf {
    for p in [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
    ] {
        let pb = PathBuf::from(p);
        if pb.exists() {
            return pb;
        }
    }
    for name in ["google-chrome", "chromium", "chromium-browser"] {
        if let Ok(out) = Command::new("which").arg(name).output() {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return PathBuf::from(s);
                }
            }
        }
    }
    panic!("No Chrome/Chromium binary found for CDP integration tests");
}

// ─── Minimal RFC 6455 WebSocket client ───────────────────────────────────────

pub struct CdpClient {
    stream: TcpStream,
    next_id: u64,
    pub errors: Vec<String>,
    buf: Vec<u8>,
}

impl CdpClient {
    fn connect(ws_url: &str) -> Result<Self, String> {
        let rest = ws_url.strip_prefix("ws://").ok_or("expected ws:// URL")?;
        let (addr, path) = rest.split_once('/').ok_or("invalid ws URL")?;
        let path = format!("/{path}");
        let mut stream = TcpStream::connect(addr).map_err(|e| format!("ws connect {addr}: {e}"))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

        let key = base64_encode(b"rust-vault-cdp01");
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;

        // Read HTTP 101 response headers (keeping any buffered trailing WS bytes).
        let mut raw = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            let n = stream.read(&mut tmp).map_err(|e| format!("ws handshake read: {e}"))?;
            if n == 0 {
                return Err("ws handshake closed".into());
            }
            raw.extend_from_slice(&tmp[..n]);
            if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let head = String::from_utf8_lossy(&raw[..header_end]);
        let expected_accept = base64_encode(&sha1(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes()));
        if !head.contains("101") || !head.contains(&expected_accept) {
            return Err(format!("bad ws handshake: {head}"));
        }
        let leftover = raw[header_end..].to_vec();
        Ok(Self { stream, next_id: 1, errors: Vec::new(), buf: leftover })
    }

    fn read_exact_buf(&mut self, n: usize) -> Result<Vec<u8>, String> {
        while self.buf.len() < n {
            let mut tmp = [0u8; 8192];
            let k = self.stream.read(&mut tmp).map_err(|e| format!("ws read: {e}"))?;
            if k == 0 {
                return Err("ws closed".into());
            }
            self.buf.extend_from_slice(&tmp[..k]);
        }
        Ok(self.buf.drain(..n).collect())
    }

    fn write_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | opcode);
        let mask = [0x37u8, 0xfa, 0x21, 0x3d];
        if payload.len() < 126 {
            frame.push(0x80 | (payload.len() as u8));
        } else if payload.len() <= u16::MAX as usize {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (i, b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i % 4]);
        }
        self.stream.write_all(&frame).map_err(|e| format!("ws write: {e}"))
    }

    fn read_message(&mut self) -> Result<String, String> {
        let mut msg = Vec::new();
        loop {
            let hdr = self.read_exact_buf(2)?;
            let fin = (hdr[0] & 0x80) != 0;
            let opcode = hdr[0] & 0x0f;
            let masked = (hdr[1] & 0x80) != 0;
            let mut len = (hdr[1] & 0x7f) as u64;
            if len == 126 {
                let ext = self.read_exact_buf(2)?;
                len = u16::from_be_bytes([ext[0], ext[1]]) as u64;
            } else if len == 127 {
                let ext = self.read_exact_buf(8)?;
                len = u64::from_be_bytes(ext.try_into().unwrap());
            }
            let mask = if masked { self.read_exact_buf(4)? } else { Vec::new() };
            let mut payload = self.read_exact_buf(len as usize)?;
            if masked {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= mask[i % 4];
                }
            }
            match opcode {
                0x9 => {
                    self.write_frame(0xA, &payload)?;
                    continue;
                }
                0x8 => return Err("ws peer closed".into()),
                0x1 | 0x0 => {
                    msg.extend_from_slice(&payload);
                    if fin {
                        return Ok(String::from_utf8_lossy(&msg).into_owned());
                    }
                }
                _ => continue,
            }
        }
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = json!({ "id": id, "method": method, "params": params }).to_string();
        self.write_frame(0x1, payload.as_bytes())?;
        loop {
            let raw = self.read_message()?;
            let val: Value = serde_json::from_str(&raw).map_err(|e| format!("bad cdp json: {e}"))?;
            if val.get("id").and_then(|v| v.as_u64()) == Some(id) {
                if let Some(err) = val.get("error") {
                    return Err(format!("CDP {method} error: {err}"));
                }
                return Ok(val.get("result").cloned().unwrap_or(Value::Null));
            }
            self.record_event(&val);
        }
    }

    fn record_event(&mut self, val: &Value) {
        let Some(method) = val.get("method").and_then(|v| v.as_str()) else { return };
        let params = val.get("params").unwrap_or(&Value::Null);
        match method {
            "Runtime.exceptionThrown" => {
                let d = &params["exceptionDetails"];
                let msg = d["exception"]["description"]
                    .as_str()
                    .or_else(|| d["text"].as_str())
                    .unwrap_or("exception");
                self.errors.push(format!("exception: {msg}"));
            }
            "Runtime.consoleAPICalled" => {
                if params["type"].as_str() == Some("error") {
                    let parts: Vec<String> = params["args"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .map(|x| {
                                    x["value"]
                                        .as_str()
                                        .or_else(|| x["description"].as_str())
                                        .unwrap_or("")
                                        .to_string()
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    self.errors.push(format!("console.error: {}", parts.join(" ")));
                }
            }
            _ => {}
        }
    }
}

// ─── Test environment (rust-vault server + headless Chrome) ──────────────────

pub fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &dst_path)?;
        } else {
            std::fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

pub struct TestEnv {
    pub tmp_dir: PathBuf,
    pub vault_dir: PathBuf,
    pub other_dir: PathBuf,
    pub port: u16,
    server: Child,
    chrome: Child,
    pub cdp: CdpClient,
    pub cdp_port: u16,
}

pub struct TestOpts<'a> {
    pub extra_fixture: Option<&'a str>,
    pub preload_js: &'a str,
    pub initial_path: &'a str,
    pub hook_graph: bool,
}

impl Default for TestOpts<'_> {
    fn default() -> Self {
        Self {
            extra_fixture: None,
            preload_js: "",
            initial_path: "/",
            hook_graph: false,
        }
    }
}

impl TestEnv {
    pub fn start(opts: TestOpts<'_>) -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let uid = format!("{}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis());
        let raw_tmp = std::env::temp_dir().join(format!("rv-cdp-{uid}"));
        std::fs::create_dir_all(&raw_tmp).unwrap();
        let tmp_dir = raw_tmp.canonicalize().unwrap();
        let vault_dir = tmp_dir.join("vtest");
        let other_dir = tmp_dir.join("otherv");
        let profile_dir = tmp_dir.join("chrome-profile");

        copy_dir_all(&root.join("tests/fixtures/vault"), &vault_dir).unwrap();
        if let Some(extra) = opts.extra_fixture {
            copy_dir_all(&root.join("tests/fixtures").join(extra), &vault_dir).unwrap();
        }
        std::fs::create_dir_all(vault_dir.join("projects/empty-sub")).unwrap();
        std::fs::create_dir_all(&other_dir).unwrap();
        std::fs::write(other_dir.join("Other.md"), "# Other\n").unwrap();
        std::fs::create_dir_all(&profile_dir).unwrap();

        let port = free_port();
        let bin = PathBuf::from(env!("CARGO_BIN_EXE_rust-vault"));
        let server = Command::new(&bin)
            .args(["--vault", vault_dir.to_str().unwrap(), "web", "--port", &port.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn rust-vault web");

        // Wait for server to accept HTTP.
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut ready = false;
        while Instant::now() < deadline {
            if let Ok((200, mut page, _)) = http_request("127.0.0.1", port, "GET", "/", "", &[]) {
                if opts.hook_graph {
                    // For graph-inspector parity: patch graph selection setter so tests can drive selection.
                    let _ = &mut page;
                }
                ready = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        assert!(ready, "rust-vault server did not start on port {port}");

        // Launch headless Chrome.
        let chrome_bin = find_chrome();
        let chrome = Command::new(&chrome_bin)
            .args([
                "--headless=new",
                "--no-sandbox",
                "--disable-gpu",
                "--disable-dev-shm-usage",
                "--window-size=1440,900",
                // A stand-in microphone for the Audio recorder test, allowed without a prompt.
                "--use-fake-ui-for-media-stream",
                "--use-fake-device-for-media-stream",
                "--remote-debugging-port=0",
                &format!("--user-data-dir={}", profile_dir.display()),
                "about:blank",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn headless chrome");

        let port_file = profile_dir.join("DevToolsActivePort");
        let cdp_deadline = Instant::now() + Duration::from_secs(15);
        let cdp_port = loop {
            if let Ok(content) = std::fs::read_to_string(&port_file) {
                if let Some(first) = content.lines().next() {
                    if let Ok(p) = first.trim().parse::<u16>() {
                        break p;
                    }
                }
            }
            assert!(Instant::now() < cdp_deadline, "Chrome DevToolsActivePort did not appear");
            std::thread::sleep(Duration::from_millis(80));
        };

        // Find page target WebSocket URL.
        let ws_url = loop {
            if let Ok((200, body, _)) = http_request("127.0.0.1", cdp_port, "GET", "/json/list", "", &[]) {
                if let Ok(arr) = serde_json::from_str::<Value>(&body) {
                    if let Some(url) = arr.as_array().and_then(|a| {
                        a.iter()
                            .find(|t| t["type"].as_str() == Some("page"))
                            .and_then(|t| t["webSocketDebuggerUrl"].as_str())
                    }) {
                        break url.to_string();
                    }
                }
            }
            assert!(Instant::now() < cdp_deadline, "Chrome page target not found");
            std::thread::sleep(Duration::from_millis(80));
        };

        let mut cdp = CdpClient::connect(&ws_url).expect("connect CDP websocket");
        cdp.call("Page.enable", json!({})).unwrap();
        cdp.call("Runtime.enable", json!({})).unwrap();

        let base_shim = format!(
            r#"
            window.__reveal = [];
            window.__opened = [];
            window.__clip = [];
            window.open = (u) => {{ window.__opened.push(String(u)); return {{}}; }};
            const _origFetch = window.fetch.bind(window);
            window.fetch = (u, o) => {{
                if (String(u).startsWith('/api/reveal')) {{
                    window.__reveal.push(String(u));
                    return Promise.resolve(new Response('{{"ok":true}}', {{ headers: {{ 'Content-Type': 'application/json' }} }}));
                }}
                return _origFetch(u, o);
            }};
            try {{
                Object.defineProperty(navigator, 'clipboard', {{
                    value: {{ writeText: async (t) => {{ window.__clip.push(String(t)); }} }},
                    configurable: true,
                }});
            }} catch (_) {{}}
            {preload}
            "#,
            preload = opts.preload_js
        );
        cdp.call("Page.addScriptToEvaluateOnNewDocument", json!({ "source": base_shim })).unwrap();
        // RV_TEST_CPU_THROTTLE=4 runs the page four times slower, to reproduce a slow CI machine here.
        if let Some(rate) = std::env::var("RV_TEST_CPU_THROTTLE").ok().and_then(|v| v.parse::<f64>().ok()).filter(|r| *r > 1.0) {
            cdp.call("Emulation.setCPUThrottlingRate", json!({ "rate": rate })).unwrap();
        }

        let url = format!("http://127.0.0.1:{port}{}", opts.initial_path);
        cdp.call("Page.navigate", json!({ "url": url })).unwrap();

        let mut env = Self { tmp_dir, vault_dir, other_dir, port, server, chrome, cdp, cdp_port };
        env.wait_for("!!document.querySelector('#sidebar .sidebar-file') && !!window.RVEditor", 12000);
        // Let initial async renders & rv-live.wasm settle.
        std::thread::sleep(Duration::from_millis(600));
        env
    }

    pub fn eval(&mut self, expr: &str) -> Value {
        let wrapped = format!("(async () => {{ {expr} }})()");
        let res = self
            .cdp
            .call(
                "Runtime.evaluate",
                json!({
                    "expression": wrapped,
                    "awaitPromise": true,
                    "returnByValue": true,
                    "userGesture": true,
                }),
            )
            .expect("CDP Runtime.evaluate");
        if let Some(exc) = res.get("exceptionDetails") {
            panic!("JS eval exception in `{expr}`: {exc}");
        }
        res["result"]["value"].clone()
    }

    pub fn eval_bool(&mut self, expr: &str) -> bool {
        self.eval(expr).as_bool().unwrap_or(false)
    }

    pub fn eval_str(&mut self, expr: &str) -> String {
        let v = self.eval(expr);
        v.as_str().map(|s| s.to_string()).unwrap_or_else(|| v.to_string())
    }

    pub fn wait_for(&mut self, cond_js: &str, timeout_ms: u64) -> bool {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            if self.eval_bool(&format!("return Boolean({cond_js});")) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        false
    }

    pub fn navigate(&mut self, path: &str) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        self.cdp.call("Page.navigate", json!({ "url": url })).unwrap();
        self.wait_for("!!document.querySelector('#sidebar .sidebar-file')", 12000);
        std::thread::sleep(Duration::from_millis(500));
    }

    /// Polls `cond_js` until it is true. Unlike `wait_for`, a check that throws, or that lands while
    /// the page is navigating, counts as "not yet".
    pub fn wait_until(&mut self, cond_js: &str, timeout_ms: u64) -> bool {
        let expr = format!("(async () => {{ try {{ return Boolean({cond_js}); }} catch (_) {{ return false; }} }})()");
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let res = self.cdp.call("Runtime.evaluate", json!({ "expression": expr, "awaitPromise": true, "returnByValue": true }));
            if res.ok().and_then(|v| v["result"]["value"].as_bool()) == Some(true) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        false
    }

    /// Marks the current page, so `wait_new_page` can tell when it has been replaced.
    pub fn mark_page(&mut self) {
        self.eval("window.__rvOldPage = true;");
    }

    /// Waits until a page loaded after `mark_page` is ready, then lets it settle.
    pub fn wait_new_page(&mut self, timeout_ms: u64) -> bool {
        let ok = self.wait_until("!window.__rvOldPage && !!document.querySelector('#sidebar .sidebar-file') && !!window.RVEditor", timeout_ms);
        std::thread::sleep(Duration::from_millis(500));
        ok
    }

    pub fn reload(&mut self) {
        // Page.reload returns before the old page is gone: without the mark, the wait could end on it.
        self.mark_page();
        self.cdp.call("Page.reload", json!({})).unwrap();
        assert!(self.wait_new_page(15000), "the page did not load again after a reload");
    }

    pub fn api(&self, method: &str, path: &str, body: &str, headers: &[(&str, &str)]) -> (u16, String) {
        let (status, resp, _) = http_request("127.0.0.1", self.port, method, path, body, headers).expect("http api call");
        (status, resp)
    }

    pub fn api_json(&self, method: &str, path: &str, body: &str) -> Value {
        let (_, resp) = self.api(method, path, body, &[]);
        serde_json::from_str(&resp).unwrap_or(Value::Null)
    }

    pub fn filtered_errors(&self) -> Vec<String> {
        self.cdp
            .errors
            .iter()
            .filter(|e| {
                !e.contains("ResizeObserver loop")
                    && !e.contains("favicon")
                    && !e.contains("tile.openstreetmap.org")
                    && !e.contains("fonts.googleapis.com")
                    && !e.contains("Failed to load resource")
                    && !e.contains("status of 400")
                    && !e.contains("status of 403")
                    && !e.contains("status of 404")
            })
            .cloned()
            .collect()
    }

    pub fn sleep_ms(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    pub fn vault_path_str(&self) -> String {
        self.vault_dir.to_string_lossy().to_string()
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        let _ = self.chrome.kill();
        let _ = self.chrome.wait();
        let _ = self.server.kill();
        let _ = self.server.wait();
        let sandbox = std::env::temp_dir().join(format!("rust-vault-sandbox-{}", self.port));
        let _ = std::fs::remove_dir_all(&sandbox);
        let _ = std::fs::remove_dir_all(&self.tmp_dir);
    }
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn read_lines_ignoring_ws(path: &Path) -> String {
    let f = std::fs::File::open(path).unwrap();
    let mut s = String::new();
    BufReader::new(f).lines().for_each(|l| {
        if let Ok(line) = l {
            s.push_str(&line);
            s.push('\n');
        }
    });
    s
}
