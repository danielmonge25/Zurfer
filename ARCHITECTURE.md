# Architecture

> Status: **planned**. Phase 0 recommends WebView2 via `wry`
> ([evaluation](docs/phase0-engine-evaluation.md)); this layout is built in
> Phase 1 once the engine is approved. Today the repo holds only the Phase 0
> proofs-of-concept in `poc/`.

## Shape

```
crates/
  app/     window, tabs, toolbar, keyboard shortcuts (the only binary)
  engine/  `Engine` trait + WebView2 implementation (all platform code here)
  shield/  ad/tracker blocking (adblock-rust), URL cleaning; no platform code
  config/  reads and writes config.toml; no platform code
```

Dependencies point one way: `app` → `engine`, `shield`, `config`. `shield`
and `config` are pure Rust, so they are unit-tested and fuzzed without a
browser.

## Data that may touch disk

Only three things, by design:

1. `config.toml` (settings, human-readable)
2. Downloads, in the folder the user picks
3. Filter lists (bundled at build time, refreshed weekly if enabled)

Everything else lives in memory. The engine runs in **InPrivate** mode with a
temporary profile folder under `%TEMP%`; it is deleted on exit and any
leftover from a crash is deleted on the next start. Session history,
closed-tab stack and the downloads list are Rust structures in RAM.

## Request path

Every request the engine makes goes through WebView2's `WebResourceRequested`
event (all sources: frames, workers) into `shield`, which answers *block* or
*allow* in well under 0.5 ms. Navigations also pass through `shield`'s URL
cleaner (tracking parameters) and the HTTPS-only check before they start.

## Processes

Zurfer's own process is small (2.7 MB idle in Phase 0); the WebView2 runtime
runs its browser, GPU and sandboxed renderer processes. Renderer processes
are capped (default 4) to trade isolation against RAM; background tabs are
suspended after 2 minutes and unloaded after 10.
