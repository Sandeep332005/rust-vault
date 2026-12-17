# Tests

```sh
tests/run.sh             # everything: Rust, editor and browser suites
tests/run.sh vault       # only browser suites whose name contains "vault"
```

| Layer | Where | What it covers |
| --- | --- | --- |
| Rust unit tests | `src/**` (`cargo test --lib`) | parsing, links, metadata, vault operations |
| Editor unit tests | `editor/test/*.test.mjs` | Live Preview decorations, blocks, code blocks, media, slash commands, find |
| Browser suites | `tests/web/*.test.js` | the real page in jsdom against a real server: tabs, folders, menus, bases, maps, graph, vaults, sandbox, Stitch look |

Each browser suite gets a fresh copy of `tests/fixtures/vault` (a small demo vault), served by the
release binary on port 3077 (`RV_TEST_PORT` to change it), so suites can create, move and delete
files freely. The map suite adds `tests/fixtures/map` on top.

Needs Rust, Node 20+ and jsdom: `npm ci --prefix editor && npm i --prefix editor --no-save jsdom@30`,
or point `JSDOM_PATH` at an existing jsdom install.
