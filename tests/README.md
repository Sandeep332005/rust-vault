# Tests

Every test is written in Rust.

```sh
tests/run.sh              # everything: Rust unit tests, then the browser suites
tests/run.sh web_bases    # only one browser suite file (web_core, web_bases, web_workspace, web_features, web_plugins)
```

| Layer | Where | What it covers |
| --- | --- | --- |
| Rust unit tests | `src/**` (`cargo test --lib`) | parsing, links, metadata, vault operations, git sync, the Live Preview parser (`src/live_parse.rs`), the coverage ledger and the website generator |
| Browser suites | `tests/web_*.rs` | the real page in headless Chrome, driven over the DevTools protocol, against a real server: tabs, folders, menus, bases, maps, graph, sketches, GitHub sync, vaults, sandbox, Live Preview, slash commands, and the core plugins in `web_plugins.rs` (unique notes, footnotes, format converter, audio recorder, page preview, web viewer, slides, workspaces) |

Each browser suite starts the release binary on a free port with a fresh copy of `tests/fixtures/vault`
(a small demo vault), so suites can create, move and delete files freely. The map suite adds
`tests/fixtures/map` on top. The shared harness is `tests/common/mod.rs`.

CI machines are slower than most laptops. To see how the suites behave there, run the page's
JavaScript several times slower:

```sh
RV_TEST_CPU_THROTTLE=4 tests/run.sh web_features
```

When the page reloads (switching vaults does), use `env.mark_page()` before the action and
`env.wait_new_page(ms)` after it, never a fixed sleep: the reload can take longer than any guess.

Needs Rust and Google Chrome (or Chromium). CI also builds `assets/rv-live.wasm.gz` from
`crates/rv-live` first; to rebuild it locally:

```sh
cargo build --manifest-path crates/rv-live/Cargo.toml --target wasm32-unknown-unknown --release
gzip -9 -n -c crates/rv-live/target/wasm32-unknown-unknown/release/rv_live.wasm > assets/rv-live.wasm.gz
```
